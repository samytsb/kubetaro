//! Word lists of the generated dataset: namespaces, applications, ExternalSecret names.

/// Namespaces, in order. The first one is the namespace of scenario S1. Beyond this list,
/// names get a numeric suffix (`team-51`).
pub(crate) const NAMESPACES: [&str; 50] = [
    "payments",
    "web",
    "batch",
    "monitoring",
    "data",
    "kube-system",
    "checkout",
    "billing",
    "auth",
    "search",
    "catalog",
    "inventory",
    "orders",
    "shipping",
    "notifications",
    "analytics",
    "ml-serving",
    "ml-training",
    "media",
    "cms",
    "api-gateway",
    "ingress",
    "logging",
    "tracing",
    "security",
    "identity",
    "fraud",
    "ledger",
    "pricing",
    "promotions",
    "recommendations",
    "reviews",
    "support",
    "chat",
    "mobile-bff",
    "partners",
    "reporting",
    "warehouse",
    "etl",
    "streaming",
    "cache",
    "storage",
    "backup",
    "ci-runners",
    "dev-tools",
    "sandbox",
    "loadtest",
    "argocd",
    "cert-manager",
    "external-secrets",
];

/// Application names used for workloads.
pub(crate) const APPS: [&str; 40] = [
    "api",
    "web",
    "frontend",
    "worker",
    "scheduler",
    "gateway",
    "auth",
    "billing",
    "checkout",
    "search",
    "indexer",
    "cart",
    "catalog",
    "inventory",
    "notifier",
    "mailer",
    "reporter",
    "exporter",
    "ingest",
    "etl",
    "cache",
    "proxy",
    "router",
    "ledger",
    "pricing",
    "orders",
    "profile",
    "media",
    "thumbnailer",
    "analytics",
    "recommender",
    "fraud",
    "tracker",
    "session",
    "feed",
    "chat",
    "upload",
    "webhook",
    "consumer",
    "sync",
];

/// Names of the ExternalSecrets of the ESO bench, one of each per namespace before a
/// numeric suffix is needed. None of them is `db-credentials` (the S1 ExternalSecret).
pub(crate) const SECRET_NAMES: [&str; 10] = [
    "database",
    "api-keys",
    "oauth-client",
    "smtp-relay",
    "redis-auth",
    "s3-access",
    "payment-gateway",
    "jwt-signing",
    "webhook-secret",
    "registry-pull",
];

/// Lower-case letters and digits Kubernetes uses for generated name suffixes (no vowels,
/// no ambiguous characters).
pub(crate) const SUFFIX_ALPHABET: &[u8] = b"bcdfghjklmnpqrstvwxz2456789";

/// The name of namespace number `index`.
pub(crate) fn namespace_name(index: usize) -> String {
    match NAMESPACES.get(index) {
        Some(name) => (*name).to_string(),
        None => format!("team-{}", index + 1),
    }
}

/// A 5-character suffix that is unique for every `number` below 27^5 (14 348 907):
/// the number is scrambled by a multiplication modulo 27^5, then written in base 27.
pub(crate) fn unique_suffix(number: u64, seed: u64) -> String {
    const BASE: u64 = 27;
    const SPACE: u64 = BASE * BASE * BASE * BASE * BASE;
    // 7 919 is prime and not a multiple of 3, so this is a bijection of 0..SPACE.
    let mut value = (number % SPACE * 7_919 + seed % SPACE) % SPACE;
    let mut characters = [0_u8; 5];
    for slot in characters.iter_mut().rev() {
        let digit = usize::try_from(value % BASE).unwrap_or(0);
        *slot = SUFFIX_ALPHABET[digit];
        value /= BASE;
    }
    characters.iter().map(|byte| char::from(*byte)).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn suffixes_are_unique() {
        let suffixes: HashSet<String> =
            (0..60_000).map(|number| unique_suffix(number, 9)).collect();
        assert_eq!(suffixes.len(), 60_000);
        assert!(suffixes.iter().all(|suffix| suffix.len() == 5));
    }

    #[test]
    fn namespaces_extend_past_the_list() {
        assert_eq!(namespace_name(0), "payments");
        assert_eq!(namespace_name(50), "team-51");
    }
}
