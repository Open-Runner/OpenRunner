//! The labels of a registration on a Gitea server. A label can say where its
//! jobs run: `name:host` or `name:docker://image`.

/// The labels of a registration that names none.
const DEFAULT_NAMES: [&str; 4] = [
    "ubuntu-latest",
    "ubuntu-26.04",
    "ubuntu-24.04",
    "ubuntu-22.04",
];

/// Where the jobs of a label run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Host,
    /// In a container of this image.
    Container(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    /// What the server gets and `runs-on` names.
    pub name: String,
    pub place: Place,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LabelError {
    #[error("it has no name")]
    NoName,
    #[error("it needs an image that is one word and starts with no '-'")]
    Image,
    #[error("jobs in Kubernetes are not supported")]
    Kubernetes,
}

/// Reads one label. A label with a `:` before any other word than `host`,
/// `docker` and `kubernetes://` is a name as a whole, and its jobs run on the
/// host.
///
/// # Errors
///
/// Fails when the label has no name, no usable image, or asks for
/// Kubernetes.
pub fn parse(text: &str) -> Result<Label, LabelError> {
    let (name, rest) = text.split_once(':').unwrap_or((text, "host"));
    let (scheme, argument) = rest.split_once(':').unwrap_or((rest, ""));
    let (name, place) = match scheme {
        "host" => (name, Place::Host),
        "docker" => {
            let image = argument.strip_prefix("//").unwrap_or(argument);
            (name, Place::Container(checked_image(image)?))
        }
        "kubernetes" if argument.len() > 2 && argument.starts_with("//") => {
            return Err(LabelError::Kubernetes);
        }
        _ => (text, Place::Host),
    };
    if name.trim().is_empty() {
        return Err(LabelError::NoName);
    }
    Ok(Label {
        name: name.to_owned(),
        place,
    })
}

/// An image that stays one argument of a command.
fn checked_image(image: &str) -> Result<String, LabelError> {
    let is_split = |c: char| c.is_whitespace() || c == '"';
    if image.is_empty() || image.starts_with('-') || image.contains(is_split) {
        return Err(LabelError::Image);
    }
    Ok(image.to_owned())
}

/// The default labels, whose jobs run in a container of `image`.
#[must_use]
pub fn defaults(image: &str) -> Vec<String> {
    DEFAULT_NAMES
        .iter()
        .map(|name| format!("{name}:docker://{image}"))
        .collect()
}

/// The names of `labels`, which were checked before.
#[must_use]
pub fn names(labels: &[String]) -> Vec<String> {
    let parsed = labels.iter().filter_map(|label| parse(label).ok());
    parsed.map(|label| label.name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_says_where_its_jobs_run() {
        for (text, name, place) in [
            ("linux", "linux", Place::Host),
            ("linux:host", "linux", Place::Host),
            (
                "ubuntu:docker://example/job:1",
                "ubuntu",
                Place::Container("example/job:1".to_owned()),
            ),
            (
                "ubuntu:docker:alpine",
                "ubuntu",
                Place::Container("alpine".to_owned()),
            ),
            ("pool:e57e18d4", "pool:e57e18d4", Place::Host),
            ("a:kubernetes", "a:kubernetes", Place::Host),
        ] {
            let name = name.to_owned();
            assert_eq!(parse(text), Ok(Label { name, place }), "{text}");
        }
    }

    #[test]
    fn a_label_that_cannot_run_is_refused() {
        for (text, error) in [
            ("", LabelError::NoName),
            (":host", LabelError::NoName),
            ("a:docker", LabelError::Image),
            ("a:docker://", LabelError::Image),
            ("a:docker://--privileged", LabelError::Image),
            ("a:docker://x --privileged", LabelError::Image),
            ("a:kubernetes://alpine", LabelError::Kubernetes),
        ] {
            assert_eq!(parse(text), Err(error), "{text}");
        }
    }
}
