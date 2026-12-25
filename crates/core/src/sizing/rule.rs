//! The value proposed for one container (rules M13 and M14 of `docs/behaviour.md`). Pure.

use kd_api::sizing::{ENOUGH_HOURS, SizedAmount, SizingReason};
use kd_api::usage::NEAR_LIMIT_PERCENT;

use crate::model::pod::ContainerResources;

/// The smallest CPU proposed, in thousandths of a core.
const LEAST_CPU: u32 = 10;

/// The smallest memory proposed, in MiB.
const LEAST_MEMORY: u32 = 32;

/// What is added to the peak of the memory.
const MEMORY_MARGIN_PERCENT: u64 = 20;

/// A request is lowered when the value proposed is this much of it or less.
const LOWER_AT_PERCENT: u64 = 75;

/// What a limit grows by.
const LIMIT_GROWTH_PERCENT: u64 = 50;

/// The steps of the CPU in ten: `10m`, `15m`, `20m`…
const CPU_STEPS: [u64; 9] = [10, 15, 20, 25, 30, 40, 50, 60, 80];

/// The steps of the memory in a power of two: `32Mi`, `40Mi`, `48Mi`, `64Mi`…
const MEMORY_STEPS: [u64; 3] = [4, 5, 6];

/// What one container used, over the Pods of its workload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Used {
    /// Thousandths of a core its busiest Pod goes over 5 % of the time.
    pub cpu_milli: Option<u32>,
    /// The peak of any of its Pods, in MiB.
    pub memory_mib: Option<u32>,
    /// The hours it was seen.
    pub hours: u32,
}

/// The percentages of the requests at which a HorizontalPodAutoscaler adds Pods.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Aims {
    /// Of the CPU.
    pub cpu: Option<u32>,
    /// Of the memory.
    pub memory: Option<u32>,
}

/// What comes of the rule.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Advice {
    /// The CPU.
    pub cpu: SizedAmount,
    /// The memory.
    pub memory: SizedAmount,
    /// Why it should be raised, the worst first.
    pub reasons: Vec<SizingReason>,
}

/// `milli` rounded up to a CPU a person would write.
pub fn round_cpu(milli: u64) -> u32 {
    round_up(milli, LEAST_CPU, &CPU_STEPS, 10)
}

/// `mib` rounded up to a memory a person would write.
pub fn round_memory(mib: u64) -> u32 {
    round_up(mib, LEAST_MEMORY, &MEMORY_STEPS, 2)
}

/// The first of `steps`, times a power of `base`, that is `value` or more.
fn round_up(value: u64, least: u32, steps: &[u64], base: u64) -> u32 {
    let value = value.max(u64::from(least));
    let mut scale = 1u64;
    while scale < u64::from(u32::MAX) {
        if let Some(step) = steps
            .iter()
            .map(|step| step * scale)
            .find(|step| *step >= value)
        {
            return u32::try_from(step).unwrap_or(u32::MAX);
        }
        scale *= base;
    }
    u32::MAX
}

/// `value` times `percent`, rounded up.
fn percent_of(value: u64, percent: u64) -> u64 {
    value.saturating_mul(percent).div_ceil(100)
}

/// Whether `used` is near `limit`.
fn is_near(used: Option<u32>, limit: Option<u32>) -> bool {
    match (used, limit) {
        (Some(used), Some(limit)) => u64::from(used) * 100 >= u64::from(limit) * NEAR_LIMIT_PERCENT,
        _ => false,
    }
}

/// What `used` needs so that a scaler that aims at `aim` percent of the request adds no Pod.
/// One that aims over the whole request asks for no less than what is used.
fn under(used: u64, aim: Option<u32>) -> u64 {
    match aim {
        Some(aim) if aim > 0 => {
            let aim = u64::from(aim.min(100));
            used.saturating_mul(100).div_ceil(aim)
        }
        _ => used,
    }
}

/// Compares what a container asks for with what it used. `killed`: one of its Pods was killed
/// for lack of memory over the same days. No value is proposed when it was not seen long
/// enough, nor when `free` is false (something else chooses its requests).
pub fn advise(
    asked: &ContainerResources,
    used: &Used,
    killed: bool,
    aims: Aims,
    free: bool,
) -> Advice {
    let proposes = free && used.hours >= ENOUGH_HOURS;
    let mut advice = Advice {
        cpu: SizedAmount {
            used: used.cpu_milli,
            request: asked.cpu_request,
            limit: asked.cpu_limit,
            ..SizedAmount::default()
        },
        memory: SizedAmount {
            used: used.memory_mib,
            request: asked.memory_request,
            limit: asked.memory_limit,
            ..SizedAmount::default()
        },
        reasons: Vec::new(),
    };

    // The memory. A container that was killed used its whole limit, whatever was measured.
    let peak = match (used.memory_mib, asked.memory_limit) {
        (Some(peak), Some(limit)) if killed => Some(peak.max(limit)),
        (peak, _) => peak,
    };
    let near = is_near(used.memory_mib, asked.memory_limit);
    if killed {
        advice.reasons.push(SizingReason::OutOfMemory);
    } else if near {
        advice.reasons.push(SizingReason::MemoryNearLimit);
    }
    let needed = peak.map(|peak| {
        let peak = u64::from(peak);
        let margin = percent_of(peak, 100 + MEMORY_MARGIN_PERCENT);
        round_memory(margin.max(under(peak, aims.memory)))
    });
    match asked.memory_request {
        None => advice.reasons.push(SizingReason::NoMemoryRequest),
        Some(request) if peak.is_some_and(|peak| peak > request) => {
            advice.reasons.push(SizingReason::MemoryOverRequest);
        }
        Some(_) => {}
    }
    if proposes {
        propose(
            &mut advice.memory,
            peak,
            needed,
            (killed || near).then_some(round_memory),
        );
    }

    // The CPU.
    let near = is_near(used.cpu_milli, asked.cpu_limit);
    if near {
        advice.reasons.push(SizingReason::CpuNearLimit);
    }
    let needed = used
        .cpu_milli
        .map(|milli| round_cpu(under(u64::from(milli), aims.cpu)));
    match asked.cpu_request {
        None => advice.reasons.push(SizingReason::NoCpuRequest),
        Some(request) if used.cpu_milli.is_some_and(|used| used > request) => {
            advice.reasons.push(SizingReason::CpuOverRequest);
        }
        Some(_) => {}
    }
    if proposes {
        propose(
            &mut advice.cpu,
            used.cpu_milli,
            needed,
            near.then_some(round_cpu),
        );
    }
    advice.reasons.sort_unstable();
    advice
}

/// Writes the values proposed in `amount`. `round`: its limit grows, rounded by it.
fn propose(
    amount: &mut SizedAmount,
    used: Option<u32>,
    needed: Option<u32>,
    round: Option<fn(u64) -> u32>,
) {
    let (Some(used), Some(needed)) = (used, needed) else {
        return;
    };
    let moves = match amount.request {
        None => true,
        Some(request) if used > request => true,
        Some(request) => u64::from(needed) * 100 <= u64::from(request) * LOWER_AT_PERCENT,
    };
    if moves {
        amount.new_request = Some(needed).filter(|needed| Some(*needed) != amount.request);
    }
    let Some(limit) = amount.limit else {
        return;
    };
    let grown = round.map_or(limit, |round| {
        round(percent_of(u64::from(limit), 100 + LIMIT_GROWTH_PERCENT))
    });
    // The API server refuses a request over its limit.
    let limit_after = grown.max(amount.request_after().unwrap_or(0));
    amount.new_limit = (limit_after > limit).then_some(limit_after);
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEEK: u32 = 7 * 24;

    fn asked(cpu: (u32, u32), memory: (u32, u32)) -> ContainerResources {
        let some = |value: u32| (value > 0).then_some(value);
        ContainerResources {
            cpu_request: some(cpu.0),
            cpu_limit: some(cpu.1),
            memory_request: some(memory.0),
            memory_limit: some(memory.1),
        }
    }

    fn used(cpu: u32, memory: u32) -> Used {
        Used {
            cpu_milli: Some(cpu),
            memory_mib: Some(memory),
            hours: WEEK,
        }
    }

    fn plain(asked: ContainerResources, used: Used) -> Advice {
        advise(&asked, &used, false, Aims::default(), true)
    }

    /// The requests and the limits proposed: `(cpu, cpu limit, memory, memory limit)`.
    fn proposed(advice: &Advice) -> [Option<u32>; 4] {
        [
            advice.cpu.new_request,
            advice.cpu.new_limit,
            advice.memory.new_request,
            advice.memory.new_limit,
        ]
    }

    #[test]
    fn a_value_is_one_a_person_would_write() {
        for (used, written) in [
            (0, 10),
            (3, 10),
            (11, 15),
            (15, 15),
            (16, 20),
            (61, 80),
            (81, 100),
            (165, 200),
            (212, 250),
            (301, 400),
            (610, 800),
            (801, 1_000),
            (1_001, 1_500),
            (12_345, 15_000),
        ] {
            assert_eq!(round_cpu(used), written, "{used}m");
        }
        for (used, written) in [
            (0, 32),
            (33, 40),
            (41, 48),
            (49, 64),
            (65, 80),
            (97, 128),
            (482, 512),
            (513, 640),
            (732, 768),
            (769, 1_024),
            (1_025, 1_280),
            (4_020, 4_096),
        ] {
            assert_eq!(round_memory(used), written, "{used}Mi");
        }
        // It never goes below what is used, up to the largest number.
        for value in (0..5_000).chain([u64::from(u32::MAX), u64::MAX]) {
            assert!(u64::from(round_cpu(value)) >= value.min(u64::from(u32::MAX)));
            assert!(u64::from(round_memory(value)) >= value.min(u64::from(u32::MAX)));
        }
    }

    #[test]
    fn a_request_far_over_the_use_is_lowered_and_its_limit_stays() {
        let advice = plain(asked((1_000, 2_000), (2_048, 3_072)), used(165, 610));
        assert_eq!(proposed(&advice), [Some(200), None, Some(768), None]);
        assert!(advice.reasons.is_empty());
    }

    #[test]
    fn a_small_difference_changes_nothing() {
        // 250m and 640 Mi are proposed: 76 % and 83 % of what is asked for.
        let advice = plain(asked((330, 0), (768, 0)), used(212, 500));
        assert_eq!(proposed(&advice), [None; 4]);
        // Three quarters, to the unit.
        let advice = plain(asked((334, 0), (0, 0)), used(212, 500));
        assert_eq!(advice.cpu.new_request, Some(250));
        // Asked for in full: the same value is no change.
        let advice = plain(asked((250, 0), (640, 0)), used(250, 500));
        assert_eq!(proposed(&advice), [None; 4]);
    }

    #[test]
    fn the_memory_is_never_proposed_under_its_peak_and_a_margin() {
        for peak in 1..4_000 {
            let advice = plain(asked((0, 0), (1_000_000, 0)), used(1, peak));
            let proposed = advice.memory.new_request.expect("far under the request");
            assert!(u64::from(proposed) * 100 >= u64::from(peak) * 120, "{peak}");
        }
    }

    #[test]
    fn a_peak_over_the_request_raises_it() {
        let advice = plain(asked((250, 0), (384, 1_024)), used(130, 520));
        assert_eq!(proposed(&advice), [Some(150), None, Some(640), None]);
        assert_eq!(advice.reasons, [SizingReason::MemoryOverRequest]);
        let advice = plain(asked((100, 0), (1_024, 0)), used(101, 800));
        assert_eq!(advice.cpu.new_request, Some(150));
        assert_eq!(advice.reasons, [SizingReason::CpuOverRequest]);
    }

    #[test]
    fn what_asks_for_nothing_gets_a_request() {
        let advice = plain(ContainerResources::default(), used(340, 890));
        assert_eq!(proposed(&advice), [Some(400), None, Some(1_280), None]);
        assert_eq!(
            advice.reasons,
            [SizingReason::NoMemoryRequest, SizingReason::NoCpuRequest]
        );
        // Not measured: nothing to propose, and the reason stays.
        let unknown = Used {
            hours: WEEK,
            ..Used::default()
        };
        let advice = plain(ContainerResources::default(), unknown);
        assert_eq!(proposed(&advice), [None; 4]);
        assert_eq!(advice.reasons.len(), 2);
    }

    #[test]
    fn a_limit_nearly_reached_grows_by_half() {
        // The memory: 1 890 of 2 048 Mi.
        let advice = plain(asked((100, 0), (1_024, 2_048)), used(62, 1_890));
        assert_eq!(advice.memory.new_request, Some(2_560));
        assert_eq!(advice.memory.new_limit, Some(3_072));
        assert_eq!(
            advice.reasons,
            [
                SizingReason::MemoryNearLimit,
                SizingReason::MemoryOverRequest
            ]
        );
        // The CPU: 382 of 400m.
        let advice = plain(asked((200, 400), (512, 1_024)), used(382, 455));
        assert_eq!(advice.cpu.new_request, Some(400));
        assert_eq!(advice.cpu.new_limit, Some(600));
        assert_eq!(
            advice.reasons,
            [SizingReason::CpuNearLimit, SizingReason::CpuOverRequest]
        );
        // 89 % is not near.
        let advice = plain(asked((400, 400), (0, 0)), used(356, 1));
        assert!(!advice.reasons.contains(&SizingReason::CpuNearLimit));
        assert_eq!(advice.cpu.new_limit, None);
    }

    #[test]
    fn a_request_never_goes_over_its_limit() {
        // 800 of 1 000 Mi, under 90 %: 1 024 Mi are asked for, and allowed.
        let advice = plain(asked((100, 0), (512, 1_000)), used(50, 800));
        assert_eq!(advice.memory.new_request, Some(1_024));
        assert_eq!(advice.memory.new_limit, Some(1_024));
        for limit in 1..2_000 {
            for part in [10, 50, 89, 90, 100] {
                let peak = (limit * part / 100).max(1);
                let advice = plain(asked((10, limit), (10, limit)), used(peak, peak));
                for amount in [advice.cpu, advice.memory] {
                    assert!(amount.request_after() <= amount.limit_after());
                    assert!(amount.limit_after() >= amount.limit);
                }
            }
        }
    }

    #[test]
    fn a_container_that_was_killed_needs_more_than_its_limit() {
        // The last measure before it was killed: 300 Mi, far from what it needed.
        let asked = asked((500, 1_000), (512, 768));
        let advice = advise(&asked, &used(205, 300), true, Aims::default(), true);
        assert_eq!(advice.memory.used, Some(300), "what was measured is shown");
        assert_eq!(advice.memory.new_request, Some(1_024));
        assert_eq!(advice.memory.new_limit, Some(1_280));
        assert_eq!(advice.cpu.new_request, Some(250));
        assert_eq!(
            advice.reasons,
            [SizingReason::OutOfMemory, SizingReason::MemoryOverRequest]
        );
    }

    #[test]
    fn a_scaler_on_a_percentage_leaves_room_for_it() {
        let asked = asked((800, 0), (4_096, 0));
        let aims = |cpu, memory| Aims { cpu, memory };
        let of = |aims| proposed(&advise(&asked, &used(212, 402), false, aims, true));
        assert_eq!(of(Aims::default()), [Some(250), None, Some(512), None]);
        // 212 / 70 % = 303.
        assert_eq!(of(aims(Some(70), None)), [Some(400), None, Some(512), None]);
        // For the memory only past the 20 % it has anyway: 402 / 50 % = 804.
        assert_eq!(of(aims(None, Some(90)))[2], Some(512));
        assert_eq!(of(aims(None, Some(50)))[2], Some(1_024));
        // Over the whole request, it never asks for less than what is used.
        assert_eq!(of(aims(Some(150), None))[0], Some(250));
        assert_eq!(of(aims(Some(0), None))[0], Some(250));
    }

    #[test]
    fn nothing_is_proposed_without_five_days_nor_beside_a_vertical_scaler() {
        let asked = asked((200, 400), (512, 768));
        let short = Used {
            hours: ENOUGH_HOURS - 1,
            ..used(382, 745)
        };
        for (used, free) in [(short, true), (used(382, 745), false)] {
            let advice = advise(&asked, &used, true, Aims::default(), free);
            assert_eq!(proposed(&advice), [None; 4]);
            assert_eq!(advice.memory.used, Some(745));
            // What was seen is still said.
            assert_eq!(advice.reasons[0], SizingReason::OutOfMemory);
        }
        let enough = Used {
            hours: ENOUGH_HOURS,
            ..used(382, 745)
        };
        let advice = advise(&asked, &enough, false, Aims::default(), true);
        assert!(advice.cpu.changes() && advice.memory.changes());
    }
}
