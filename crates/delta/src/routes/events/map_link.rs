use std::time::Duration;

use reqwest::{redirect::Policy, Url};

/// Short links a phone's "Share" gives; only these hosts are ever requested.
fn is_short_link(url: &Url) -> bool {
    match url.host_str() {
        Some("maps.app.goo.gl") => true,
        Some("goo.gl") => url.path().starts_with("/maps"),
        _ => false,
    }
}

fn is_google_maps(url: &Url) -> bool {
    url.host_str()
        .map(|host| {
            host == "google.com"
                || host.ends_with(".google.com")
                || host.starts_with("www.google.")
                || host.starts_with("maps.google.")
        })
        .unwrap_or(false)
}

/// The Google Maps link to store for an event. A short share link
/// (maps.app.goo.gl) hides the place behind a redirect the browser cannot
/// follow, so the map preview could not show it; it is swapped for the full
/// link it points at. Redirects are followed by hand and only while they stay
/// on the short-link hosts, so a link can never make the server fetch an
/// arbitrary address. Anything else, or a failed lookup, is stored as typed.
pub async fn resolve_maps_link(link: Option<String>) -> Option<String> {
    let link = link?.trim().to_string();
    let mut url = match Url::parse(&link) {
        Ok(url) if is_short_link(&url) => url,
        _ => return Some(link),
    };

    let client = match reqwest::Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
    {
        Ok(client) => client,
        Err(_) => return Some(link),
    };

    for _ in 0..3 {
        let next = client
            .get(url.clone())
            .send()
            .await
            .ok()
            .and_then(|res| {
                res.headers()
                    .get(reqwest::header::LOCATION)?
                    .to_str()
                    .ok()
                    .map(str::to_string)
            })
            .and_then(|location| url.join(&location).ok());
        match next {
            Some(next) if is_google_maps(&next) => return Some(next.to_string()),
            Some(next) if is_short_link(&next) => url = next,
            _ => break,
        }
    }
    Some(link)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_short_maps_links_are_followed() {
        let u = |s: &str| Url::parse(s).unwrap();
        assert!(is_short_link(&u("https://maps.app.goo.gl/abc123")));
        assert!(is_short_link(&u("https://goo.gl/maps/abc123")));
        assert!(!is_short_link(&u("https://goo.gl/other")));
        assert!(!is_short_link(&u("http://169.254.169.254/latest")));
        assert!(is_google_maps(&u("https://www.google.com/maps/place/X")));
        assert!(is_google_maps(&u("https://maps.google.com/?q=X")));
        assert!(!is_google_maps(&u("https://google.com.evil.io/maps")));
    }
}
