use super::*;
use rumqttc::{AsyncClient, Event, Incoming, MqttOptions, Outgoing, QoS, Transport};
use rusqlite::OptionalExtension;
use std::time::Duration;
#[derive(Serialize, Deserialize)]
pub struct Broker {
    pub host: String,
    pub port: u16,
    pub instance: String,
    #[serde(default)]
    pub tls: bool,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}
pub fn configure(c: &rusqlite::Connection, json: &str) -> Result<()> {
    let b: Broker = serde_json::from_str(json).map_err(err)?;
    if b.host.trim().is_empty()
        || b.port == 0
        || b.instance.is_empty()
        || b.instance.contains(['+', '#', '/', '\0'])
    {
        return Err("请检查服务器、端口和实例名称。".into());
    }
    setting(c, "broker", json)
}
pub fn setting(c: &rusqlite::Connection, k: &str, v: &str) -> Result<()> {
    c.execute(
        "insert into config values(?,?) on conflict(key) do update set value=excluded.value",
        [k, v],
    )
    .map_err(err)?;
    Ok(())
}
pub fn read(c: &rusqlite::Connection, k: &str) -> Result<Option<String>> {
    c.query_row("select value from config where key=?", [k], |r| r.get(0))
        .optional()
        .map_err(err)
}
pub async fn listen() {
    loop {
        if let Ok(mut c) = db::open() {
            if let Ok(Some(config)) = read(&c, "broker") {
                if let Err(e) = session(&mut c, &config).await {
                    let _ = setting(&c, "mqtt_status", &format!("连接中断 · {e}"));
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}
async fn session(c: &mut rusqlite::Connection, config: &str) -> Result<()> {
    let b: Broker = serde_json::from_str(config).map_err(err)?;
    let base = format!("label-printer/{}", b.instance);
    let mut opts = MqttOptions::new(b.instance, b.host, b.port);
    opts.set_keep_alive(Duration::from_secs(25))
        .set_max_packet_size(268_435_455, 268_435_455)
        .set_clean_session(false)
        .set_manual_acks(true);
    if b.tls {
        opts.set_transport(Transport::tls_with_default_config());
    }
    if !b.username.is_empty() {
        opts.set_credentials(b.username, b.password);
    }
    let (client, mut eventloop) = AsyncClient::new(opts, 32);
    let mut connected = false;
    let mut pending = None;
    let mut packet = None;
    loop {
        if read(c, "broker")?.as_deref() != Some(config) {
            return Ok(());
        }
        if connected && pending.is_none() {
            let event = c
                .query_row(
                    "select seq,job,payload from events order by seq limit 1",
                    [],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()
                .map_err(err)?;
            if let Some((seq, id, payload)) = event {
                client
                    .publish(
                        format!("{base}/status/{id}"),
                        QoS::AtLeastOnce,
                        false,
                        payload,
                    )
                    .await
                    .map_err(err)?;
                pending = Some(seq);
            }
        }
        let Ok(ev) = tokio::time::timeout(Duration::from_millis(400), eventloop.poll()).await
        else {
            continue;
        };
        match ev.map_err(err)? {
            Event::Incoming(Incoming::ConnAck(_)) => {
                client
                    .subscribe(format!("{base}/print"), QoS::AtLeastOnce)
                    .await
                    .map_err(err)?;
                setting(c, "mqtt_status", "在线")?;
                connected = true;
            }
            Event::Incoming(Incoming::Publish(msg)) => {
                let conn = &mut *c;
                let mut id = "error".to_owned();
                let outcome = (|| {
                    if msg.retain {
                        return Err("忽略保留的打印指令".into());
                    }
                    let r: Request = serde_json::from_slice(&msg.payload).map_err(err)?;
                    id = r.job_id.to_string();
                    if r.raster.is_some() {
                        return Err("MQTT 打印请提供模板".into());
                    }
                    db::submit_from(conn, &r, "MQTT")
                })();
                let payload=match outcome{Err(e)=>serde_json::json!({"job_id":id,"error":e}),Ok(_)=>serde_json::from_str(&conn.query_row("select json_object('job_id',id,'state',phase,'version',version,'device',machine,'reason',reason,'completed',done,'total',total) from jobs where id=?",[&id],|r|r.get::<_,String>(0)).map_err(err)?).map_err(err)?};
                conn.execute(
                    "insert into events(job,payload) values(?,?)",
                    [id, payload.to_string()],
                )
                .map_err(err)?;
                client.ack(&msg).await.map_err(err)?;
            }
            Event::Outgoing(Outgoing::Publish(pk)) => packet = Some(pk),
            Event::Incoming(Incoming::PubAck(a)) if packet == Some(a.pkid) => {
                if let Some(seq) = pending.take() {
                    c.execute("delete from events where seq=?", [seq])
                        .map_err(err)?;
                }
                packet = None;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
    };
    fn receive(s: &mut TcpStream) -> (u8, Vec<u8>) {
        let mut byte = [0];
        s.read_exact(&mut byte).unwrap();
        let header = byte[0];
        let mut len = 0;
        for shift in [0, 7, 14, 21] {
            s.read_exact(&mut byte).unwrap();
            len += usize::from(byte[0] & 127) << shift;
            if byte[0] < 128 {
                break;
            }
        }
        let mut body = vec![0; len];
        s.read_exact(&mut body).unwrap();
        (header, body)
    }
    fn command(s: &mut TcpStream, id: Uuid, packet: u16, dup: bool) {
        let topic = b"label-printer/test/print";
        let mut body = Vec::from((topic.len() as u16).to_be_bytes());
        body.extend(topic);
        body.extend(packet.to_be_bytes());
        body.extend(
            serde_json::to_vec(
                &serde_json::json!({"job_id":id,"device":Uuid::nil(),"title":"MOS","template":crate::storage::presets()[0].template}),
            )
            .unwrap(),
        );
        let mut bytes = vec![if dup { 0x3a } else { 0x32 }];
        let mut n = body.len();
        loop {
            let b = (n % 128) as u8;
            n /= 128;
            bytes.push(if n > 0 { b | 128 } else { b });
            if n == 0 {
                break;
            }
        }
        bytes.extend(body);
        s.write_all(&bytes).unwrap()
    }
    #[test]
    fn broker_redelivery_creates_one_task_and_reports_its_uuid() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let id = Uuid::new_v4();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
            assert_eq!(receive(&mut s).0, 0x10);
            s.write_all(&[0x20, 2, 0, 0]).unwrap();
            let (h, sub) = receive(&mut s);
            assert_eq!(h, 0x82);
            s.write_all(&[0x90, 3, sub[0], sub[1], 1]).unwrap();
            command(&mut s, id, 1, false);
            command(&mut s, id, 1, true);
            let mut confirms = 0;
            let mut reported = false;
            while confirms < 2 || !reported {
                let (h, b) = receive(&mut s);
                match h >> 4 {
                    4 => confirms += 1,
                    3 => {
                        let n = usize::from(u16::from_be_bytes([b[0], b[1]]));
                        assert_eq!(
                            &b[2..2 + n],
                            format!("label-printer/test/status/{id}").as_bytes()
                        );
                        let v: serde_json::Value = serde_json::from_slice(&b[4 + n..]).unwrap();
                        assert_eq!(v["state"], "queued");
                        s.write_all(&[0x40, 2, b[2 + n], b[3 + n]]).unwrap();
                        reported = true;
                    }
                    v => panic!("unexpected packet {v}"),
                }
            }
        });
        let mut c = rusqlite::Connection::open_in_memory().unwrap();
        db::init(&c).unwrap();
        let config = format!(r#"{{"instance":"test","host":"127.0.0.1","port":{port}}}"#);
        configure(&c, &config).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let _ = tokio::time::timeout(Duration::from_secs(10), session(&mut c, &config))
                .await
                .unwrap();
        });
        server.join().unwrap();
        assert_eq!(db::jobs(&c).unwrap().len(), 1);
    }
}
