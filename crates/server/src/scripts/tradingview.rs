//! Finds open scripts on TradingView and reads their code. Only when the person asks for one, and
//! never while the switch in Settings is off.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;

use super::Refusal;
use crate::providers::{ProviderError, http::Http, limiter::Limiter};

pub const WWW: &str = "https://www.tradingview.com";
pub const PINE: &str = "https://pine-facade.tradingview.com";

/// The list of TradingView's own scripts hardly ever changes.
const FRESH: Duration = Duration::from_secs(24 * 3600);
const OWN_SHOWN: usize = 6;
const CLOSED: &str =
    "The author keeps the code of this script closed, so it cannot be brought over.";
const CHANGED: &str = "TradingView answered in a way that Wickit does not know. Paste the code of the script instead.";

/// A script in a list of search results.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    /// TradingView's name for it, to ask for it with.
    pub part: String,
    pub name: String,
    pub author: String,
    pub link: String,
    pub likes: u64,
    /// Whether its code can be read.
    pub open: bool,
}

/// A script with its code.
#[derive(Debug, Clone, PartialEq)]
pub struct Fetched {
    pub part: String,
    pub name: String,
    pub author: String,
    pub link: String,
    pub version: String,
    pub source: String,
}

pub struct TradingView {
    http: Http,
    www: String,
    pine: String,
    own: Mutex<Option<(Instant, Vec<Found>)>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Code {
    script_name: String,
    script_access: String,
    source: String,
    version: String,
    #[serde(default)]
    extra: Extra,
}

#[derive(Default, Deserialize)]
struct Extra {
    #[serde(default)]
    kind: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    script_name: String,
    script_access: String,
    script_id_part: String,
    #[serde(default)]
    extra: Extra,
}

#[derive(Deserialize)]
struct Results {
    results: Vec<Hit>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hit {
    /// The last part of its address.
    image_url: String,
    script_name: String,
    script_id_part: String,
    #[serde(default)]
    access: u8,
    #[serde(default)]
    agree_count: u64,
    author: Author,
    #[serde(default)]
    extra: Extra,
}

#[derive(Deserialize)]
struct Author {
    username: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Library {
    lib_id: String,
    script_id_part: String,
    version: String,
}

/// The short code of a script in its address, wherever it stands in the text: `…/script/AbC123xy-Name/`.
pub fn code_in(link: &str) -> Option<&str> {
    let (site, rest) = link.split_once("tradingview.com/")?;
    // Not `nottradingview.com`.
    if !(site.is_empty() || site.ends_with(['.', '/'])) {
        return None;
    }
    let mut parts = rest.split(['/', '?', '#']);
    // Some addresses begin with a language.
    let code = parts
        .by_ref()
        .take(3)
        .find(|p| *p == "script")
        .and(parts.next())?;
    let code = code.split('-').next().unwrap_or(code);
    let fits = (4..=16).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphanumeric());
    fits.then_some(code)
}

/// Whether this can be one of TradingView's names for scripts, such as `PUB;0a1b2c` or `STD;MACD`.
pub fn plausible(part: &str) -> bool {
    part.len() <= 200
        && part.split_once(';').is_some_and(|(kind, name)| {
            matches!(kind, "PUB" | "STD")
                && !name.is_empty()
                && name.bytes().all(|b| b.is_ascii_graphic())
        })
}

fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn unreachable(e: &ProviderError) -> Refusal {
    tracing::warn!(error = %e, "TradingView failed");
    match e {
        ProviderError::Busy => {
            Refusal::Away("TradingView is asking us to slow down. Try again in a minute.".into())
        }
        _ => Refusal::Away("TradingView could not be reached. Try again in a moment.".into()),
    }
}

fn changed(why: impl std::fmt::Display) -> Refusal {
    tracing::warn!(%why, "an unknown answer from TradingView");
    Refusal::Away(CHANGED.into())
}

impl TradingView {
    pub fn new([www, pine]: &[String; 2]) -> Self {
        Self {
            http: Http::new(Limiter::new(Duration::from_millis(300), 6)),
            www: www.clone(),
            pine: pine.clone(),
            own: Mutex::default(),
        }
    }

    /// Follows a link to the page of a script and reads its code.
    pub async fn by_link(&self, code: &str) -> Result<Fetched, Refusal> {
        let page = self.page(code).await?;
        let idea = idea(&page, code).ok_or_else(|| changed("no script on its page"))?;
        let text = |at: &str| {
            idea.pointer(at)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let part = text("/script/script_id_part");
        if !plausible(&part) {
            return Err(changed("no name on its page"));
        }
        if idea
            .pointer("/script/access")
            .and_then(Value::as_u64)
            .is_some_and(|a| a > 1)
        {
            return Err(Refusal::Useless(CLOSED.into()));
        }
        self.by_part(
            &part,
            text("/user/username"),
            format!("{WWW}/script/{code}/"),
        )
        .await
    }

    pub async fn by_part(
        &self,
        part: &str,
        author: String,
        link: String,
    ) -> Result<Fetched, Refusal> {
        let code = self.code(part, "last").await?;
        if code.extra.kind == "library" {
            return Err(Refusal::Useless(
                "This is a library for other scripts. It draws nothing itself.".into(),
            ));
        }
        Ok(Fetched {
            part: part.to_owned(),
            name: code.script_name,
            author,
            link,
            version: code.version,
            source: code.source,
        })
    }

    /// The code of a library such as `TradingView/ta/9`.
    pub async fn library(&self, path: &str) -> Result<String, Refusal> {
        let missing = || {
            Refusal::Useless(format!(
                "The library {path} is not on TradingView, or it is private."
            ))
        };
        let url = format!("{}/pine-facade/lib_list/", self.pine);
        let answer = self.http.send(&url, &[("lib_id_prefix", path)], &[]).await;
        let answer = answer.map_err(|e| unreachable(&e))?;
        if !answer.status.is_success() {
            return Err(missing());
        }
        let list: Vec<Library> = answer.json().map_err(changed)?;
        let found = list
            .into_iter()
            .find(|l| l.lib_id == path)
            .ok_or_else(missing)?;
        Ok(self
            .code(&found.script_id_part, &found.version)
            .await?
            .source)
    }

    /// TradingView's own scripts with these words in their name, then the ones that people published.
    pub async fn find(&self, words: &str) -> Result<Vec<Found>, Refusal> {
        let (own, published) = tokio::join!(self.own(), self.published(words));
        let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        let mut found: Vec<Found> = own.unwrap_or_default();
        found.retain(|f| {
            let name = f.name.to_lowercase();
            words.iter().all(|w| name.contains(w))
        });
        // The closest name first.
        found.sort_by_key(|f| f.name.len());
        found.truncate(OWN_SHOWN);
        match published {
            Ok(list) => found.extend(list),
            Err(e) if found.is_empty() => return Err(e),
            Err(_) => {}
        }
        Ok(found)
    }

    async fn published(&self, words: &str) -> Result<Vec<Found>, Refusal> {
        let url = format!("{}/pubscripts-suggest-json/", self.www);
        let answer = self.http.send(&url, &[("search", words)], &[]).await;
        let answer = answer.map_err(|e| unreachable(&e))?;
        if !answer.status.is_success() {
            return Err(changed(answer.status));
        }
        let Results { results } = answer.json().map_err(changed)?;
        Ok(results
            .into_iter()
            .filter(|h| h.extra.kind != "library" && plausible(&h.script_id_part))
            .map(|h| Found {
                link: format!("{WWW}/script/{}/", encoded(&h.image_url)),
                part: h.script_id_part,
                name: h.script_name,
                author: h.author.username,
                likes: h.agree_count,
                open: h.access == 1,
            })
            .collect())
    }

    async fn own(&self) -> Result<Vec<Found>, Refusal> {
        let mut own = self.own.lock().await;
        if let Some((at, list)) = &*own
            && at.elapsed() < FRESH
        {
            return Ok(list.clone());
        }
        let url = format!("{}/pine-facade/list", self.pine);
        let answer = self.http.send(&url, &[("filter", "standard")], &[]).await;
        let all: Vec<Listed> = answer
            .map_err(|e| unreachable(&e))?
            .json()
            .map_err(changed)?;
        let list: Vec<Found> = all
            .into_iter()
            .filter(|l| l.script_access == "open_no_auth" && l.extra.kind != "library")
            .filter(|l| plausible(&l.script_id_part))
            .map(|l| Found {
                part: l.script_id_part,
                name: l.script_name,
                author: "TradingView".into(),
                link: String::new(),
                likes: 0,
                open: true,
            })
            .collect();
        *own = Some((Instant::now(), list.clone()));
        Ok(list)
    }

    async fn code(&self, part: &str, version: &str) -> Result<Code, Refusal> {
        let url = format!(
            "{}/pine-facade/get/{}/{}",
            self.pine,
            encoded(part),
            encoded(version)
        );
        let answer = self.http.send(&url, &[("no_4096", "true")], &[]).await;
        let answer = answer.map_err(|e| unreachable(&e))?;
        match answer.status.as_u16() {
            200 => {}
            401 | 403 => return Err(Refusal::Useless(CLOSED.into())),
            404 => {
                return Err(Refusal::Missing(
                    "TradingView does not have this script any more.".into(),
                ));
            }
            other => return Err(changed(other)),
        }
        let code: Code = answer.json().map_err(changed)?;
        if code.source.is_empty() || !code.script_access.starts_with("open") {
            return Err(Refusal::Useless(CLOSED.into()));
        }
        Ok(code)
    }

    /// The page behind a short code. TradingView sends us on to the full address, on the same site.
    async fn page(&self, code: &str) -> Result<String, Refusal> {
        let start = format!("/script/{code}");
        let mut path = format!("{start}/");
        for _ in 0..3 {
            let url = format!("{}{path}", self.www);
            let answer = self
                .http
                .send(&url, &[], &[])
                .await
                .map_err(|e| unreachable(&e))?;
            match answer.status.as_u16() {
                200 => return Ok(String::from_utf8_lossy(&answer.body).into_owned()),
                404 | 410 => {
                    return Err(Refusal::Missing(
                        "There is no script at this address.".into(),
                    ));
                }
                301 | 302 | 303 | 307 | 308 => {}
                other => return Err(changed(other)),
            }
            let next = answer.location.unwrap_or_default();
            let next = next.strip_prefix(&self.www).unwrap_or(&next);
            if !next.starts_with(&start) {
                return Err(Refusal::Missing(
                    "There is no script at this address.".into(),
                ));
            }
            path = next.to_owned();
        }
        Err(changed("too many redirects"))
    }
}

/// What the page says about the script it is for. Others, such as related ones, are on it too.
fn idea(page: &str, code: &str) -> Option<Value> {
    const START: &str = "<script type=\"application/prs.init-data+json\"";
    page.split(START)
        .skip(1)
        .filter_map(|block| block.split_once('>')?.1.split_once("</script>"))
        .filter(|(json, _)| json.contains("ssrIdeaData"))
        .filter_map(|(json, _)| serde_json::from_str::<Value>(json).ok())
        .flat_map(|all| all.as_object().cloned().unwrap_or_default())
        .filter_map(|(_, mut v)| Some(v.get_mut("ssrIdeaData")?.take()))
        .find(|idea| idea["uuid"] == code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_code_in_every_kind_of_address() {
        for link in [
            "https://www.tradingview.com/script/AbC123xy",
            "https://www.tradingview.com/script/AbC123xy/",
            "https://www.tradingview.com/script/AbC123xy-Some-Name-v1-1/?utm=1",
            "tradingview.com/script/AbC123xy#comments",
            "https://de.tradingview.com/script/AbC123xy-%D0%9A/",
            "https://www.tradingview.com/de/script/AbC123xy/",
        ] {
            assert_eq!(code_in(link), Some("AbC123xy"), "{link}");
        }
        for link in [
            "https://www.tradingview.com/chart/AbC123xy/",
            "https://nottradingview.com/script/AbC123xy/",
            "https://www.tradingview.com/script/../../etc/",
            "https://www.tradingview.com/script/",
            "AbC123xy",
        ] {
            assert_eq!(code_in(link), None, "{link}");
        }
    }

    #[test]
    fn asks_only_for_names_that_can_exist() {
        assert!(plausible("PUB;0a1b2c3d"));
        assert!(plausible("STD;24h%Volume"));
        assert!(!plausible("USER;0a1b2c3d"));
        assert!(!plausible("PUB;"));
        assert!(!plausible("STD;a b"));
        assert_eq!(encoded("STD;24h%Volume/.."), "STD%3B24h%25Volume%2F..");
    }

    #[test]
    fn reads_the_script_that_the_page_is_for() {
        let block = |uuid: &str, part: &str| {
            format!(
                r#"<script type="application/prs.init-data+json" nonce="x">{{"abc":{{"ssrIdeaData":{{"uuid":"{uuid}","script":{{"script_id_part":"{part}"}}}}}}}}</script>"#
            )
        };
        let page = format!(
            "<html>{}{}</html>",
            block("other", "PUB;1"),
            block("mine", "PUB;2")
        );
        assert_eq!(
            idea(&page, "mine").unwrap()["script"]["script_id_part"],
            "PUB;2"
        );
        assert!(idea(&page, "nobody").is_none());
    }
}
