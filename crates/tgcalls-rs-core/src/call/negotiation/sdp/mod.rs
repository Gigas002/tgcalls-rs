//! The few things a call reads from session descriptions itself, or takes out of them.

#[cfg(test)]
mod tests;

/// A description without its candidates: ours are sent in messages of their own, some under
/// another name, and the peer's may have names where addresses belong.
pub(super) fn without_candidates(sdp: &str) -> String {
    sdp.split_inclusive('\n')
        .filter(|line| !line.starts_with("a=candidate:") && !line.starts_with("a=end-of-cand"))
        .collect()
}

/// The candidates in a description.
pub(super) fn candidates(sdp: &str) -> impl Iterator<Item = &str> {
    sdp.lines().filter(|line| line.starts_with("a=candidate:"))
}

/// The value of the first `a=<name>:` line.
pub(in crate::call) fn attribute<'a>(sdp: &'a str, name: &str) -> Option<&'a str> {
    sdp.lines().find_map(|line| {
        line.strip_prefix("a=")?
            .strip_prefix(name)?
            .strip_prefix(':')
    })
}
