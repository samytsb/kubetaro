//! The names of the images: whether a report is about the image a Pod runs. Pure.

/// The registry of an image that names none.
const USUAL_HOST: &str = "docker.io";

/// An image, taken apart.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct ImageName {
    host: String,
    path: String,
    /// `None` with a digest only.
    tag: Option<String>,
    digest: Option<String>,
}

impl ImageName {
    /// `nginx` is `docker.io/library/nginx:latest`, as for the kubelet.
    pub(super) fn parse(image: &str) -> ImageName {
        let (name, digest) = match image.split_once('@') {
            Some((name, digest)) => (name, Some(digest.to_string())),
            None => (image, None),
        };
        // The colon of a port is before the last slash.
        let path_at = name.rfind('/').map_or(0, |slash| slash + 1);
        let (name, tag) = match name[path_at..].split_once(':') {
            Some((last, tag)) => (&name[..path_at + last.len()], Some(tag.to_string())),
            None => (name, None),
        };
        let (host, path) = match name.split_once('/') {
            Some((first, rest)) if first.contains(['.', ':']) || first == "localhost" => {
                (first, rest)
            }
            _ => (USUAL_HOST, name),
        };
        let host = match host {
            "index.docker.io" | "registry-1.docker.io" => USUAL_HOST,
            host => host,
        };
        let path = if host == USUAL_HOST && !path.contains('/') {
            format!("library/{path}")
        } else {
            path.to_string()
        };
        let tag = tag.or_else(|| digest.is_none().then(|| "latest".to_string()));
        ImageName {
            host: host.to_string(),
            path,
            tag,
            digest,
        }
    }

    /// Whether a report about `repository` and `tag` is about this image. The report does not
    /// name the registry in its columns; for an image by digest it has no tag.
    pub(super) fn is(&self, repository: &str, tag: &str) -> bool {
        let short = |path: &str| path.trim_start_matches("library/").to_string();
        // Some versions write the registry in the repository.
        let theirs = ImageName::parse(repository).path;
        short(&theirs) == short(&self.path)
            && (self.digest.is_some() || self.tag.as_deref().unwrap_or_default() == tag)
    }
}

/// The name of the image of a report, for one no Pod names.
pub(super) fn named(repository: &str, tag: &str) -> String {
    if tag.is_empty() {
        repository.to_string()
    } else {
        format!("{repository}:{tag}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_ways_to_write_an_image_are_one() {
        for image in [
            "nginx",
            "nginx:latest",
            "library/nginx",
            "docker.io/library/nginx:latest",
            "index.docker.io/library/nginx",
        ] {
            assert_eq!(
                ImageName::parse(image),
                ImageName::parse("nginx"),
                "{image}"
            );
        }
        assert_ne!(ImageName::parse("nginx:1.27"), ImageName::parse("nginx"));
        assert_ne!(ImageName::parse("ghcr.io/nginx"), ImageName::parse("nginx"));
    }

    #[test]
    fn a_report_is_about_an_image_by_its_repository_and_its_tag() {
        let is =
            |image: &str, repository: &str, tag: &str| ImageName::parse(image).is(repository, tag);
        assert!(is("nginx:1.27", "library/nginx", "1.27"));
        assert!(is("registry.local:5000/shop/api:2.4", "shop/api", "2.4"));
        assert!(is("ghcr.io/shop/api:2.4", "ghcr.io/shop/api", "2.4"));
        assert!(!is("ghcr.io/shop/api:2.5", "shop/api", "2.4"));
        assert!(!is("ghcr.io/shop/web:2.4", "shop/api", "2.4"));
        // By digest, the report has no tag: the ReplicaSet it belongs to says the rest.
        assert!(is("ghcr.io/shop/api:2.4@sha256:ab", "shop/api", ""));
        assert!(is("ghcr.io/shop/api@sha256:ab", "shop/api", "2.4"));
        assert!(!is("ghcr.io/shop/api:2.4", "shop/api", ""));
    }
}
