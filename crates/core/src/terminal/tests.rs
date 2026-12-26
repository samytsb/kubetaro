use proptest::prelude::*;

use super::*;

fn terminal(cols: u16, rows: u16) -> Terminal {
    Terminal::new(TerminalSize { cols, rows })
}

/// The lines on screen, as text.
fn shown(terminal: &Terminal) -> Vec<String> {
    texts(&terminal.view(None))
}

fn texts(view: &TerminalView) -> Vec<String> {
    view.lines.iter().map(|line| line.text()).collect()
}

fn point(line: u64, cell: u16) -> TerminalPoint {
    TerminalPoint { line, cell }
}

#[test]
fn a_prompt_and_an_answer_are_drawn_with_their_colours() {
    let mut terminal = terminal(40, 3);
    let answered =
        terminal.write(b"/ # ls\r\n\x1b[1;34mbin\x1b[0m  \x1b[38;5;196mred\x1b[0m\r\n/ # ");
    assert!(answered.is_empty());
    assert_eq!(shown(&terminal), ["/ # ls", "bin  red", "/ #"]);

    let view = terminal.view(None);
    let runs = &view.lines[1].runs;
    assert_eq!(runs[0].style.text, TerminalColor::Named(4));
    assert!(runs[0].style.bold);
    assert_eq!(runs[0].cells, 3);
    assert_eq!(runs[1].style, TerminalStyle::default());
    // 196 is the red of the cube, whatever the theme.
    assert_eq!(runs[2].style.text, TerminalColor::Rgb(255, 0, 0));
    assert_eq!(view.cursor, Some(point(2, 4)));
}

#[test]
fn a_blank_end_is_kept_only_where_it_shows() {
    let mut terminal = terminal(20, 2);
    terminal.write(b"a   \r\n\x1b[7mstatus    \x1b[0m   ");
    let view = terminal.view(None);
    assert_eq!(view.lines[0].text(), "a");
    // The bar of `less` and `top` goes to its end.
    assert_eq!(view.lines[1].text(), "status    ");
}

#[test]
fn the_lines_that_leave_the_screen_are_kept_with_their_number() {
    let mut terminal = terminal(20, 3);
    for number in 0..10 {
        terminal.write(format!("line {number}\r\n").as_bytes());
    }
    let now = terminal.view(None);
    assert_eq!(texts(&now), ["line 8", "line 9", ""]);
    assert_eq!((now.oldest, now.first, now.newest), (0, 8, 8));

    let above = terminal.view(Some(2));
    assert_eq!(texts(&above), ["line 2", "line 3", "line 4"]);
    assert_eq!(above.cursor, None);

    // The program goes on: the same place shows the same lines.
    terminal.write(b"more\r\nand more\r\n");
    assert_eq!(texts(&terminal.view(Some(2))), texts(&above));
    // Past the end, the last screen.
    assert_eq!(terminal.view(Some(500)).first, terminal.view(None).first);
}

#[test]
fn the_history_has_a_limit_and_the_oldest_line_goes_first() {
    let mut terminal = Terminal::with_history(TerminalSize { cols: 20, rows: 2 }, 5);
    for number in 0..20 {
        terminal.write(format!("{number}\r\n").as_bytes());
    }
    let view = terminal.view(Some(0));
    assert_eq!(terminal.history.len(), 5);
    assert_eq!(view.oldest, 14);
    assert_eq!(texts(&view), ["14", "15"]);
}

#[test]
fn a_burst_of_lines_loses_none_of_them() {
    // One byte a line: the most lines that one read can push off the screen.
    let mut quick = terminal(20, 4);
    quick.write(b"start\r");
    quick.write(&[b'\n'; 3_000]);
    // 3 000 line feeds from the first row: all but the last three left the screen.
    assert_eq!(quick.view(None).newest, 2_997);
    assert_eq!(quick.line(0).expect("the first line").text(), "start");

    let mut numbers = terminal(20, 4);
    let burst: String = (0..3_000).map(|number| format!("{number}\r\n")).collect();
    numbers.write(burst.as_bytes());
    for number in [0, 1, 1_499, 2_996] {
        let line = numbers.line(number).expect("a line of the past");
        assert_eq!(line.text(), number.to_string());
    }
}

#[test]
fn clear_forgets_the_past_too() {
    let mut terminal = terminal(20, 2);
    terminal.write(b"secret\r\none\r\ntwo\r\n");
    assert!(terminal.view(None).newest > 0);
    // In two parts, as a network may cut it.
    terminal.write(b"\x1b[H\x1b[2J\x1b[3");
    terminal.write(b"J$ ");
    let view = terminal.view(Some(0));
    assert_eq!(view.oldest, view.newest);
    assert_eq!(texts(&view), ["$", ""]);
    assert!(!terminal.text(point(0, 0), point(99, 0)).contains("secret"));
}

#[test]
fn a_full_screen_program_has_nothing_above_and_gives_the_shell_back() {
    let mut terminal = terminal(20, 2);
    terminal.write(b"one\r\ntwo\r\nthree\r\n$ top");
    terminal.write(b"\x1b[?1049h\x1b[?1h\x1b[HMem: 12%");
    let view = terminal.view(Some(0));
    assert!(view.modes.full_screen);
    assert!(view.modes.application_cursor);
    assert_eq!(texts(&view), ["Mem: 12%", ""]);
    assert_eq!(view.oldest, view.newest);

    terminal.write(b"\x1b[?1l\x1b[?1049l");
    assert_eq!(texts(&terminal.view(Some(0))), ["one", "two"]);
    assert_eq!(shown(&terminal), ["three", "$ top"]);
}

#[test]
fn the_terminal_answers_where_the_cursor_is_and_what_it_is() {
    let mut terminal = terminal(40, 5);
    // The `sh` of busybox asks at each prompt, and waits for the answer.
    assert_eq!(terminal.write(b"\r\n/ # \x1b[6n"), b"\x1b[2;5R");
    assert_eq!(terminal.write(b"\x1b[5n\x1b[c"), b"\x1b[0n\x1b[?1;2c");
    assert!(terminal.write(b"\x1b[>c").starts_with(b"\x1b[>"));
}

#[test]
fn a_container_never_reaches_the_clipboard_nor_reads_a_title_back() {
    let mut terminal = terminal(40, 2);
    let answered =
        terminal.write(b"\x1b]52;c;aGVsbG8=\x07\x1b]52;c;?\x07\x1b]2;rm -rf /\x07\x1b[21tok");
    assert!(answered.is_empty(), "{answered:?}");
    assert_eq!(shown(&terminal), ["ok", ""]);
}

#[test]
fn the_boxes_of_a_program_without_utf8_are_drawn() {
    let mut terminal = terminal(20, 3);
    terminal.write(b"\x1b(0lqqk\x1b(B lqqk\r\n");
    // The other way in: a second alphabet, then SO and SI.
    terminal.write(b"\x1b)0\x0ex\x0fx\r\n\x1b(0\x1b[1mq\x1b[0m\x1b(B");
    assert_eq!(shown(&terminal), ["┌──┐ lqqk", "│x", "─"]);
}

#[test]
fn a_repeat_draws_no_more_than_a_screen() {
    let mut terminal = terminal(20, 3);
    terminal.write(b"x\x1b[65535b");
    assert!(terminal.view(None).newest <= 3);
    terminal.write(b"\x1b[2J\x1b[Hab\x1b[3b");
    assert_eq!(shown(&terminal)[0], "abbbb");
}

/// `printf '\\033[%0254db' 0` in a container: a sequence longer than what is kept of one.
#[test]
fn a_repeat_with_a_very_long_count_breaks_nothing() {
    for digits in 250..=260 {
        let mut terminal = terminal(20, 3);
        let sequence = format!("x\x1b[{}b\r\nafter", "0".repeat(digits));
        terminal.write(sequence.as_bytes());
        assert!(
            shown(&terminal).contains(&String::from("after")),
            "{digits}"
        );
    }
}

#[test]
fn a_wide_character_is_put_in_its_own_place() {
    let mut terminal = terminal(20, 2);
    terminal.write("a漢b🚀é e\u{301}".as_bytes());
    let line = Arc::clone(&terminal.view(None).lines[0]);
    let placed: Vec<(&str, u16)> = line
        .runs
        .iter()
        .filter(|run| run.placed)
        .map(|run| (run.text.as_str(), run.cells))
        .collect();
    assert_eq!(placed, [("漢", 2), ("🚀", 2), ("e\u{301}", 1)]);
    assert_eq!(line.cells(), 9);
}

#[test]
fn a_wide_character_cut_by_a_narrower_panel_stays_inside() {
    let mut terminal = terminal(22, 2);
    terminal.write("0123456789012345678漢".as_bytes());
    assert_eq!(terminal.view(None).lines[0].cells(), 21);
    terminal.resize(TerminalSize { cols: 20, rows: 2 });
    assert!(terminal.view(None).lines[0].cells() <= 20);
}

#[test]
fn a_selection_gives_the_text_as_the_program_wrote_it() {
    let mut terminal = terminal(20, 3);
    // 26 letters over two lines, then a short line that leaves a blank end.
    terminal.write(b"abcdefghijklmnopqrstuvwxyz\r\nshort   \r\nlast");
    assert_eq!(
        terminal.text(point(0, 0), point(3, 1)),
        "abcdefghijklmnopqrstuvwxyz\nshort\nla"
    );
    // From right to left it is the same text.
    assert_eq!(
        terminal.text(point(3, 1), point(0, 18)),
        "stuvwxyz\nshort\nla"
    );
    terminal.write("\r\n漢字".as_bytes());
    // Half of an ideogram takes it whole.
    assert_eq!(terminal.text(point(4, 1), point(4, 2)), "漢字");
}

#[test]
fn a_new_size_keeps_the_last_lines_and_the_ones_that_leave() {
    let mut terminal = terminal(20, 4);
    terminal.write(b"1\r\n2\r\n3\r\n4");
    assert!(terminal.resize(TerminalSize { cols: 30, rows: 2 }));
    assert!(!terminal.resize(TerminalSize { cols: 30, rows: 2 }));
    assert_eq!(shown(&terminal), ["3", "4"]);
    assert_eq!(texts(&terminal.view(Some(0))), ["1", "2"]);
    // Taller again: the lines above stay above, the program draws from where it is.
    terminal.resize(TerminalSize { cols: 30, rows: 4 });
    assert_eq!(terminal.view(None).lines.len(), 4);
    assert_eq!(terminal.text(point(0, 0), point(3, 5)), "1\n2\n3\n4");
}

#[test]
fn a_line_of_the_past_keeps_the_width_it_was_written_with() {
    let mut terminal = terminal(30, 2);
    terminal.write(b"abcdefghijklmnopqrstuvwxyz\r\n2\r\nabcdefghijklmnopqrstuvwxyz");
    terminal.resize(TerminalSize { cols: 20, rows: 2 });
    let view = terminal.view(Some(0));
    let cells: Vec<u16> = view.lines.iter().map(|line| line.cells()).collect();
    assert_eq!((view.first, view.newest, cells), (0, 1, vec![26, 1]));
    // On the screen nothing is wider than it.
    assert_eq!(shown(&terminal), ["2", "abcdefghijklmnopqrst"]);
}

#[test]
fn a_terminal_says_its_size_and_never_its_text() {
    let mut terminal = terminal(20, 2);
    terminal.write(b"hunter2");
    assert!(!format!("{terminal:?}").contains("hunter2"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Whatever a container writes, and however the panel is resized meanwhile, the app
    /// stands and every view has its rows.
    #[test]
    fn no_bytes_can_break_the_terminal(
        steps in prop::collection::vec(
            (
                prop::collection::vec(
                    prop_oneof![
                        3 => any::<u8>().prop_map(|byte| vec![byte]),
                        2 => Just(b"\x1b[".to_vec()),
                        2 => "[0-9;?]{0,6}[@-~]".prop_map(String::into_bytes),
                        1 => Just("漢\u{301}🚀\u{fe0f}\u{200d}".as_bytes().to_vec()),
                        1 => Just(b"\x1b[?1049h".to_vec()),
                        1 => Just(b"\x1b[?1049l".to_vec()),
                        1 => Just(b"\r\n".to_vec()),
                    ],
                    0..40,
                ),
                20u16..90,
                2u16..30,
            ),
            1..6,
        )
    ) {
        let mut terminal = Terminal::with_history(TerminalSize { cols: 20, rows: 2 }, 50);
        for (parts, cols, rows) in steps {
            terminal.write(&parts.concat());
            terminal.resize(TerminalSize { cols, rows });
            for top in [None, Some(0), Some(u64::MAX)] {
                let view = terminal.view(top);
                prop_assert_eq!(view.lines.len(), usize::from(rows));
                // A line of the past keeps the width it was written with, 89 at most here.
                for (number, line) in (view.first..).zip(&view.lines) {
                    let widest = if number < view.newest { 89 } else { cols };
                    prop_assert!(line.cells() <= widest);
                }
                prop_assert!(view.oldest <= view.first && view.first <= view.newest);
            }
            let _ = terminal.text(point(0, 0), point(u64::MAX, u16::MAX));
        }
    }
}
