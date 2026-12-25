use std::{env, fmt, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use wickit_alerts::push::{ReqwestTransport, Transport};

use crate::{
    alerts::post,
    auth::Mode,
    providers::{
        Backoff, Provider,
        alpaca::{self, Alpaca},
        binance::{self, Binance},
        coinbase::{self, Coinbase},
        demo::Demo,
        hyperliquid::{self, Hyperliquid},
        kraken::{self, Kraken},
        oanda::{self, Oanda},
    },
    scripts::tradingview,
    vault::Credentials,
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
    /// One address, or two separated by a comma: the second is for when the first does not answer.
    pub binance_rest: String,
    pub binance_ws: String,
    pub hyperliquid_rest: String,
    pub hyperliquid_ws: String,
    /// Prices, paper trading, live prices.
    pub alpaca: [String; 3],
    /// Requests, live prices.
    pub oanda: [String; 2],
    /// Pages, script sources.
    pub tradingview: [String; 2],
    /// Unlocks the saved keys of the data services.
    pub key_file: PathBuf,
    /// How long an upstream subscription outlives its last viewer.
    pub linger: Duration,
    pub backoff: Backoff,
    /// How notifications leave the server.
    pub push: PushVia,
    /// `mailto:` or https address that push services may write to.
    pub push_contact: String,
}

/// Tests and pictures put something of their own in place of the internet.
#[derive(Clone, Default)]
pub struct PushVia(pub Option<Arc<dyn Transport>>);

impl fmt::Debug for PushVia {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.is_some() { "own" } else { "internet" })
    }
}

impl PushVia {
    pub fn transport(&self) -> Result<Arc<dyn Transport>, reqwest::Error> {
        Ok(match &self.0 {
            Some(own) => own.clone(),
            None => Arc::new(ReqwestTransport::new()?),
        })
    }
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        Self::from(|key| env::var(key).ok().filter(|v| !v.is_empty()))
    }

    fn from(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let or = |key: &str, default: &str| get(key).unwrap_or_else(|| default.to_owned());
        let on = |key: &str| get(key).is_some_and(|v| v == "1");
        let url = |key: &str, default: &str| or(key, default).trim_end_matches('/').to_owned();
        let bind: SocketAddr = or("WICKIT_BIND", "127.0.0.1:8095")
            .parse()
            .map_err(|_| "WICKIT_BIND must look like 127.0.0.1:8095".to_owned())?;
        let auth = match or("WICKIT_AUTH", "tailscale").as_str() {
            "tailscale" => Mode::Tailscale,
            "accounts" => Mode::Accounts,
            "open" if bind.ip().is_loopback() || on("WICKIT_ALLOW_OPEN") => Mode::Open,
            "open" => {
                return Err(
                    "WICKIT_AUTH=open lets anyone in, so it needs a loopback WICKIT_BIND or WICKIT_ALLOW_OPEN=1"
                        .into(),
                );
            }
            _ => return Err("WICKIT_AUTH must be tailscale, accounts or open".into()),
        };
        let data = PathBuf::from(or("WICKIT_DATA", "./data"));
        Ok(Self {
            bind,
            key_file: get("WICKIT_KEY_FILE").map_or_else(|| data.join("vault.key"), PathBuf::from),
            data,
            web: or("WICKIT_WEB", "./web/dist").into(),
            auth,
            demo: on("WICKIT_DEMO"),
            coinbase_rest: url("WICKIT_COINBASE_REST", coinbase::REST),
            coinbase_ws: url("WICKIT_COINBASE_WS", coinbase::WS),
            kraken_rest: url("WICKIT_KRAKEN_REST", kraken::REST),
            kraken_ws: url("WICKIT_KRAKEN_WS", kraken::WS),
            binance_rest: url("WICKIT_BINANCE_REST", binance::REST),
            binance_ws: url("WICKIT_BINANCE_WS", binance::WS),
            hyperliquid_rest: url("WICKIT_HYPERLIQUID_REST", hyperliquid::REST),
            hyperliquid_ws: url("WICKIT_HYPERLIQUID_WS", hyperliquid::WS),
            alpaca: [
                url("WICKIT_ALPACA_DATA", alpaca::DATA),
                url("WICKIT_ALPACA_PAPER", alpaca::PAPER),
                url("WICKIT_ALPACA_WS", alpaca::WS),
            ],
            oanda: [
                url("WICKIT_OANDA_REST", oanda::REST),
                url("WICKIT_OANDA_STREAM", oanda::STREAM),
            ],
            tradingview: [
                url("WICKIT_TRADINGVIEW_WWW", tradingview::WWW),
                url("WICKIT_TRADINGVIEW_PINE", tradingview::PINE),
            ],
            linger: Duration::from_secs(30),
            push: PushVia::default(),
            push_contact: or("WICKIT_PUSH_CONTACT", post::CONTACT),
            backoff: Backoff::new(Duration::from_secs(1), Duration::from_secs(60)),
        })
    }

    pub fn providers(&self, vault: &Arc<dyn Credentials>) -> Vec<Arc<dyn Provider>> {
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
        all.push(Arc::new(Binance::new(
            &self.binance_rest,
            self.binance_ws.clone(),
            self.backoff.clone(),
        )));
        all.push(Arc::new(Alpaca::new(
            self.alpaca.clone(),
            vault.clone(),
            self.backoff.clone(),
        )));
        all.push(Arc::new(Oanda::new(
            self.oanda.clone(),
            vault.clone(),
            self.backoff.clone(),
        )));
        // Last: a share from its own exchange comes before the contract on it.
        all.push(Arc::new(Hyperliquid::new(
            self.hyperliquid_rest.clone(),
            self.hyperliquid_ws.clone(),
            self.backoff.clone(),
        )));
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::MemoryVault;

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
        assert_eq!(c.bind.to_string(), "127.0.0.1:8095");
        assert_eq!(c.auth, Mode::Tailscale);
        assert!(!c.demo);
        assert_eq!(c.key_file, PathBuf::from("./data/vault.key"));
        let vault: Arc<dyn Credentials> = Arc::new(MemoryVault::default());
        assert_eq!(c.providers(&vault).len(), 6);
    }

    #[test]
    fn open_mode_refuses_a_public_address() {
        let public = ("WICKIT_BIND", "0.0.0.0:8095");
        let open = ("WICKIT_AUTH", "open");
        assert!(config(&[public, open]).is_err());
        assert!(config(&[open]).is_ok());
        assert!(config(&[public, open, ("WICKIT_ALLOW_OPEN", "1")]).is_ok());
        assert!(config(&[public]).is_ok());
        assert!(config(&[("WICKIT_AUTH", "none")]).is_err());
        assert!(config(&[("WICKIT_BIND", "nonsense")]).is_err());
    }
}
