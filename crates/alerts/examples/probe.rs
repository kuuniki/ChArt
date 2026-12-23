//! Manual check against the real push services, using made-up device addresses:
//! `cargo run -p wickit-alerts --example probe`.
//! "Gone" or a complaint about the device means our signature and headers were accepted;
//! a complaint about the token (`BadJwtToken`, `VapidPkHashMismatch`) means they were not.
//! With `ENDPOINT P256DH AUTH` as arguments it sends a real test message to that device.

use wickit_alerts::push::*;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    const KEY: &str =
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";
    let key = match std::env::var("VAPID_PRIVATE_KEY") {
        Ok(text) => VapidKey::from_private_string(&text)?,
        Err(_) => VapidKey::generate()?,
    };
    let sender = PushSender::new(ReqwestTransport::new()?, key, "mailto:alerts@example.com")?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let devices = match args.as_slice() {
        [endpoint, p256dh, auth] => vec![PushSubscription::new(endpoint, p256dh, auth)?],
        _ => [
            "https://web.push.apple.com/QOnotarealdevice",
            "https://fcm.googleapis.com/fcm/send/not:arealdevice",
            "https://updates.push.services.mozilla.com/wpush/v2/notarealdevice",
        ]
        .into_iter()
        .map(|url| PushSubscription::new(url, KEY, AUTH))
        .collect::<Result<_, _>>()?,
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs() as i64;
    let message = PushMessage {
        tag: "probe:1".into(),
        title: "Wickit test".into(),
        body: "Notifications work.".into(),
        path: "/".into(),
    };
    for device in &devices {
        let result = sender
            .send(
                device,
                &"https://wickit.example".parse()?,
                &message,
                Options::default(),
                now,
            )
            .await?;
        println!("{}: {result:?}", device.endpoint.origin());
    }
    Ok(())
}
