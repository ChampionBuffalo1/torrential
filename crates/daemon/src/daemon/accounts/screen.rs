//! What screen a session is on, read from its user agent.

/// Screens named whole, before any browser or system.
const DEVICES: [(&str, &str); 4] =
    [("web0s", "LG TV"), ("webos", "LG TV"), ("tizen", "Samsung TV"), ("torrential/", "torrential player")];
/// Browsers, each before any whose name its agent also carries: Chrome's says Safari, Edge's says
/// Chrome.
const BROWSERS: [(&str, &str); 10] = [
    ("edg/", "Edge"),
    ("edga/", "Edge"),
    ("edgios/", "Edge"),
    ("opr/", "Opera"),
    ("samsungbrowser/", "Samsung Internet"),
    ("firefox/", "Firefox"),
    ("fxios/", "Firefox"),
    ("crios/", "Chrome"),
    ("chrome/", "Chrome"),
    ("safari/", "Safari"),
];
/// Systems, each before any whose name its agent also carries: an iPhone's says Mac OS X,
/// Android's says Linux.
const SYSTEMS: [(&str, &str); 8] = [
    ("iphone", "iPhone"),
    ("ipad", "iPad"),
    ("android", "Android"),
    ("windows", "Windows"),
    ("cros ", "ChromeOS"),
    ("mac os x", "macOS"),
    ("macintosh", "macOS"),
    ("linux", "Linux"),
];

/// A user agent, lower-cased as the engine keeps it, as a person names the screen: `Firefox on
/// Linux`, `Safari on iPhone`, `LG TV`, or the half of browser and system it names. None for an
/// agent that names neither, such as curl's.
pub(crate) fn screen(agent: &str) -> Option<String> {
    let find =
        |names: &[(&str, &'static str)]| names.iter().find(|(mark, _)| agent.contains(mark)).map(|&(_, name)| name);
    if let Some(device) = find(&DEVICES) {
        return Some(device.to_string());
    }
    match (find(&BROWSERS), find(&SYSTEMS)) {
        (Some(browser), Some(system)) => Some(format!("{browser} on {system}")),
        (one, other) => one.or(other).map(str::to_string),
    }
}

#[cfg(test)]
mod tests {
    use super::screen;

    /// Real user agents, lower-cased as `http.rs` keeps them, and the screen each names.
    const AGENTS: [(&str, Option<&str>); 12] = [
        ("mozilla/5.0 (x11; linux x86_64; rv:133.0) gecko/20100101 firefox/133.0", Some("Firefox on Linux")),
        (
            "mozilla/5.0 (iphone; cpu iphone os 17_0 like mac os x) applewebkit/605.1.15 (khtml, like gecko) version/17.0 mobile/15e148 safari/604.1",
            Some("Safari on iPhone"),
        ),
        (
            "mozilla/5.0 (macintosh; intel mac os x 10_15_7) applewebkit/605.1.15 (khtml, like gecko) version/18.1 safari/605.1.15",
            Some("Safari on macOS"),
        ),
        (
            "mozilla/5.0 (windows nt 10.0; win64; x64) applewebkit/537.36 (khtml, like gecko) chrome/131.0.0.0 safari/537.36 edg/131.0.0.0",
            Some("Edge on Windows"),
        ),
        (
            "mozilla/5.0 (linux; android 10; k) applewebkit/537.36 (khtml, like gecko) chrome/131.0.0.0 mobile safari/537.36",
            Some("Chrome on Android"),
        ),
        (
            "mozilla/5.0 (iphone; cpu iphone os 17_0 like mac os x) applewebkit/605.1.15 (khtml, like gecko) crios/131.0.6778.73 mobile/15e148 safari/604.1",
            Some("Chrome on iPhone"),
        ),
        (
            "mozilla/5.0 (x11; cros x86_64 14541.0.0) applewebkit/537.36 (khtml, like gecko) chrome/131.0.0.0 safari/537.36",
            Some("Chrome on ChromeOS"),
        ),
        (
            "mozilla/5.0 (linux; android 14; sm-s918b) applewebkit/537.36 (khtml, like gecko) samsungbrowser/26.0 chrome/122.0.0.0 mobile safari/537.36",
            Some("Samsung Internet on Android"),
        ),
        (
            "mozilla/5.0 (web0s; linux/smarttv) applewebkit/537.36 (khtml, like gecko) chrome/87.0.4280.88 safari/537.36 webappmanager",
            Some("LG TV"),
        ),
        (
            "mozilla/5.0 (smart-tv; linux; tizen 6.0) applewebkit/537.36 (khtml, like gecko) samsungbrowser/4.0 chrome/76.0.3809.146 tv safari/537.36",
            Some("Samsung TV"),
        ),
        ("torrential/0.9.0 (linux)", Some("torrential player")),
        ("curl/8.5.0", None),
    ];

    #[test]
    fn a_lower_cased_user_agent_names_its_screen() {
        for (agent, named) in AGENTS {
            assert_eq!(screen(agent).as_deref(), named, "{agent}");
        }
    }
}
