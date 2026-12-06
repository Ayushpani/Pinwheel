//! The guide: a page that explains Pinwheel, with a wheel to try. It is
//! built into the app and opened in the browser from a local file, so it
//! works offline and screen readers can read all of it.

const PAGE: &str = include_str!("../assets/guide.html");
const LOGO: &str = include_str!("../../../assets/logo/pinwheel.svg");

/// The guide, with the logo and version filled in.
pub fn page() -> String {
    // The logo is decoration next to the name, so screen readers skip it.
    let logo = match (LOGO.find("<title>"), LOGO.find("</title>")) {
        (Some(a), Some(b)) => format!("{}{}", &LOGO[..a], &LOGO[b + "</title>".len()..]),
        _ => LOGO.to_string(),
    };
    let logo = logo
        .trim()
        .replacen("<svg ", "<svg aria-hidden=\"true\" ", 1);
    PAGE.replace("<!--LOGO-->", &logo)
        .replace("<!--VERSION-->", env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_every_blank() {
        let p = page();
        assert!(!p.contains("<!--"), "a placeholder was left");
        assert!(p.contains("<svg aria-hidden=\"true\""));
        assert!(p.contains(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn needs_no_internet() {
        // Only the SVG namespace may look like a web address.
        let p = page().replace("http://www.w3.org/2000/svg", "");
        assert!(
            !p.contains("http://") && !p.contains("https://"),
            "the guide must work offline"
        );
    }
}
