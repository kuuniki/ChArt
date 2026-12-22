use std::{env, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use crate::{
    auth::Mode,
    providers::{
        Backoff, Provider,
        coinbase::{self, Coinbase},
        demo::Demo,
        kraken::{self, Kraken},
    },
};

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: SocketAddr,
    pub data: PathBuf,
    pub web: PathBuf,
    pub auth: Mode,
    pub demo: bool,
    pub coinbase_rest: String,
    pub coinbase_ws: String,
    pub kraken_rest: String,
    pub kraken_ws: String,
    /// How long an upstream subscription outlives its last viewer.
    pub linger: Duration,
    pub backoff: Backoff,
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        Self::from(|key| env::var(key).ok().filter(|v| !v.is_empty()))
    }

    fn from(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let or = |key: &str, default: &str| get(key).unwrap_or_else(|| default.to_owned());
        let on = |key: &str| get(key).is_some_and(|v| v == "1");
        let url = |key: &str, default: &str| or(key, default).trim_end_matches('/').to_owned();
        let bind: SocketAddr = or("WICKLINE_BIND", "127.0.0.1:8480")
            .parse()
            .map_err(|_| "WICKLINE_BIND must look like 127.0.0.1:8480".to_owned())?;
        let auth = match or("WICKLINE_AUTH", "tailscale").as_str() {
            "tailscale" => Mode::Tailscale,
            "open" if bind.ip().is_loopback() || on("WICKLINE_ALLOW_OPEN") => Mode::Open,
            "open" => {
                return Err(
                    "WICKLINE_AUTH=open lets anyone in, so it needs a loopback WICKLINE_BIND or WICKLINE_ALLOW_OPEN=1"
                        .into(),
                );
            }
            _ => return Err("WICKLINE_AUTH must be tailscale or open".into()),
        };
        Ok(Self {
            bind,
            data: or("WICKLINE_DATA", "./data").into(),
            web: or("WICKLINE_WEB", "./web/dist").into(),
            auth,
            demo: on("WICKLINE_DEMO"),
            coinbase_rest: url("WICKLINE_COINBASE_REST", coinbase::REST),
            coinbase_ws: url("WICKLINE_COINBASE_WS", coinbase::WS),
            kraken_rest: url("WICKLINE_KRAKEN_REST", kraken::REST),
            kraken_ws: url("WICKLINE_KRAKEN_WS", kraken::WS),
            linger: Duration::from_secs(30),
            backoff: Backoff::new(Duration::from_secs(1), Duration::from_secs(60)),
        })
    }

    pub fn providers(&self) -> Vec<Arc<dyn Provider>> {
        let mut all: Vec<Arc<dyn Provider>> = Vec::new();
        if self.demo {
            all.push(Arc::new(Demo::default()));
        }
        all.push(Arc::new(Coinbase::new(
            self.coinbase_rest.clone(),
            self.coinbase_ws.clone(),
            self.backoff.clone(),
        )));
        all.push(Arc::new(Kraken::new(
            self.kraken_rest.clone(),
            self.kraken_ws.clone(),
            self.backoff.clone(),
        )));
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(pairs: &[(&str, &str)]) -> Result<Config, String> {
        Config::from(|key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| (*v).to_owned())
        })
    }

    #[test]
    fn defaults_are_private() {
        let c = config(&[]).unwrap();
        assert_eq!(c.bind.to_string(), "127.0.0.1:8480");
        assert_eq!(c.auth, Mode::Tailscale);
        assert!(!c.demo);
        assert_eq!(c.providers().len(), 2);
    }

    #[test]
    fn open_mode_refuses_a_public_address() {
        let public = ("WICKLINE_BIND", "0.0.0.0:8480");
        let open = ("WICKLINE_AUTH", "open");
        assert!(config(&[public, open]).is_err());
        assert!(config(&[open]).is_ok());
        assert!(config(&[public, open, ("WICKLINE_ALLOW_OPEN", "1")]).is_ok());
        assert!(config(&[public]).is_ok());
        assert!(config(&[("WICKLINE_AUTH", "none")]).is_err());
        assert!(config(&[("WICKLINE_BIND", "nonsense")]).is_err());
    }
}
