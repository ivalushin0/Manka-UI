//! Windows strategies ported from Flowseal/zapret-discord-youtube.
//!
//! Flowseal's BAT files are MIT-licensed and are the common upstream for the
//! Windows Zapret GUIs. Manka does not download that repository at runtime:
//! the useful pipelines are reproduced here with the blobs that ship in the
//! official bol-van `zapret-win-bundle` (`fake_default_tls`,
//! `fake_default_quic`, zero blobs). Exact Flowseal blob files (`tls_google`,
//! `stun2`, `tls_4pda`, …) are not part of that bundle, so the structure and
//! fooling are kept while the payload falls back to the engine's built-ins.
//!
//! The profiles mirror Flowseal's layout: HTTP, TLS, QUIC, Discord voice,
//! Discord media on high TCP ports, and a separate YouTube TLS profile.

use crate::model::{Engine, Source, Strategy};

fn fs_strategy(id: &str, name: &str, template: String) -> Strategy {
    let mut s = Strategy::new(id, Engine::Zapret2, name, template);
    s.source = Source::Builtin;
    s.description = Some(
        "Портировано из Flowseal/zapret-discord-youtube (MIT). Blob-файлы заменены встроенными fake_default_tls/fake_default_quic."
            .into(),
    );
    s.tags = ["flowseal", "youtube", "discord", "general"]
        .iter()
        .map(|t| t.to_string())
        .collect();
    s
}

/// Shared multi-profile skeleton. `tls`, `quic`, `voice`, `media` and
/// `youtube` are complete desync argument groups for each profile.
fn skeleton(tls: &str, quic: &str, voice: &str, media: &str, youtube: &str) -> String {
    format!(
        "--wf-tcp-out=80,443,2053,2083,2087,2096,8443 \
--wf-udp-out=443,19294-19344,50000-50100 \
\
--filter-tcp=80 --filter-l7=http --hostlist-exclude=$EXCLUDE --payload=http_req \
--lua-desync=fake:blob=fake_default_http:tcp_md5 \
--new \
--filter-tcp=443 --filter-l7=tls --hostlist-exclude=$EXCLUDE --payload=tls_client_hello {tls} \
--new \
--filter-udp=443 --filter-l7=quic --hostlist-exclude=$EXCLUDE --payload=quic_initial {quic} \
--new \
--filter-udp=19294-19344,50000-50100 --filter-l7=discord,stun --payload=discord_ip_discovery,stun {voice} \
--new \
--filter-tcp=2053,2083,2087,2096,8443 --hostlist-domains=discord.media --payload=tls_client_hello {media} \
--new \
--filter-tcp=443 --hostlist-domains=youtube.com,googlevideo.com,youtubei.googleapis.com --payload=tls_client_hello {youtube}"
    )
}

pub fn strategies() -> Vec<Strategy> {
    vec![
        // general.bat: multisplit with a 681-byte overlapping ClientHello.
        fs_strategy(
            "flowseal-general",
            "Flowseal · General (multisplit seqovl)",
            skeleton(
                "--lua-desync=multisplit:pos=1:seqovl=681:seqovl_pattern=fake_default_tls:ip_id=zero",
                "--lua-desync=fake:blob=fake_default_quic:repeats=6",
                "--lua-desync=fake:blob=0x00000000000000000000000000000000:repeats=6",
                "--lua-desync=multisplit:pos=1:seqovl=681:seqovl_pattern=fake_default_tls",
                "--lua-desync=multisplit:pos=1:seqovl=681:seqovl_pattern=fake_default_tls:ip_id=zero",
            ),
        ),
        // ALT10: two timestamp-fooled fakes, one generic TLS and one "vk"
        // style substitute (the second uses the same built-in blob).
        fs_strategy(
            "flowseal-alt10",
            "Flowseal · ALT10 (двойной fake + ts)",
            skeleton(
                "--lua-desync=fake:blob=fake_default_tls:tcp_ts=-1000:repeats=6 \
--lua-desync=fake:blob=fake_default_tls:tcp_ts=-1000:repeats=6",
                "--lua-desync=fake:blob=fake_default_quic:repeats=6",
                "--lua-desync=fake:blob=0x00000000000000000000000000000000:repeats=6",
                "--lua-desync=fake:blob=fake_default_tls:tcp_ts=-1000:repeats=6 \
--lua-desync=multisplit:pos=1:seqovl=681:seqovl_pattern=fake_default_tls",
                "--lua-desync=fake:blob=fake_default_tls:tcp_ts=-1000:repeats=6",
            ),
        ),
        // ALT11: timestamp fake then a split overlapping a real ClientHello.
        fs_strategy(
            "flowseal-alt11",
            "Flowseal · ALT11 (fake ts → seqovl)",
            skeleton(
                "--lua-desync=fake:blob=fake_default_tls:tcp_ts=-1000:repeats=8 \
--lua-desync=multisplit:pos=1,midsld:seqovl=664:seqovl_pattern=fake_default_tls:optional",
                "--lua-desync=fake:blob=fake_default_quic:repeats=6",
                "--lua-desync=fake:blob=0x00000000000000000000000000000000:repeats=6",
                "--lua-desync=fake:blob=fake_default_tls:tcp_ts=-1000:repeats=8 \
--lua-desync=multisplit:pos=1:seqovl=664:seqovl_pattern=fake_default_tls:optional",
                "--lua-desync=fake:blob=fake_default_tls:tcp_ts=-1000:repeats=8 \
--lua-desync=multisplit:pos=1:seqovl=681:seqovl_pattern=fake_default_tls:optional",
            ),
        ),
        // ALT12: hostfakesplit (Google SNI substitution) for TLS, the same
        // trick for Discord media; QUIC and voice stay close to ALT11.
        fs_strategy(
            "flowseal-alt12",
            "Flowseal · ALT12 (hostfakesplit)",
            skeleton(
                "--lua-desync=hostfakesplit:host=www.google.com:tcp_ts=-1000:tcp_md5:repeats=4",
                "--lua-desync=fake:blob=fake_default_quic:repeats=6",
                "--lua-desync=fake:blob=0x00000000000000000000000000000000:repeats=6",
                "--lua-desync=hostfakesplit:host=www.google.com:tcp_ts=-1000:tcp_md5:repeats=4",
                "--lua-desync=hostfakesplit:host=www.google.com:tcp_ts=-1000:tcp_md5:repeats=4",
            ),
        ),
        // ALT14: zero-byte fake + TLS fake + multidisorder around host/SNI
        // markers; the QUIC profile adds a UDP length stabiliser.
        fs_strategy(
            "flowseal-alt14",
            "Flowseal · ALT14 (zero fake + multidisorder)",
            skeleton(
                "--lua-desync=fake:blob=fake_default_tls:tcp_seq=-10000:tcp_ack=-66000:ip_id=zero:repeats=7 \
--lua-desync=multidisorder:pos=1,midsld",
                "--lua-desync=fake:blob=fake_default_quic:repeats=6 \
--lua-desync=udplen:increment=32:min=1200:max=1300",
                "--lua-desync=fake:blob=0x00000000:tcp_seq=-10000:tcp_ack=-66000:repeats=5 \
--lua-desync=fake:blob=0x00000000000000000000000000000000:repeats=2",
                "--lua-desync=fake:blob=fake_default_tls:tls_mod=rnd,dupsid,sni=www.google.com:tcp_seq=-10000:tcp_ack=-66000:ip_id=zero:repeats=7 \
--lua-desync=multidisorder:pos=1,midsld",
                "--lua-desync=fake:blob=0x00000000:tcp_seq=-10000:tcp_ack=-66000:ip_id=zero:repeats=11 \
--lua-desync=fake:blob=fake_default_tls:tls_mod=rnd,dupsid,sni=www.google.com:tcp_seq=-10000:tcp_ack=-66000:ip_id=zero:repeats=7 \
--lua-desync=multidisorder:pos=1,sld+2,midsld+2,endhost-3:ip_id=zero",
            ),
        ),
        // SIMPLE FAKE: the smallest Flowseal-style profile, useful on ISPs
        // where the heavier multisplit is throttled.
        fs_strategy(
            "flowseal-simple-fake",
            "Flowseal · Simple Fake",
            skeleton(
                "--lua-desync=fake:blob=fake_default_tls:tcp_ts=-1000:tcp_md5:repeats=6",
                "--lua-desync=fake:blob=fake_default_quic:repeats=6",
                "--lua-desync=fake:blob=0x00000000000000000000000000000000:repeats=6",
                "--lua-desync=fake:blob=fake_default_tls:tcp_ts=-1000:tcp_md5:repeats=6",
                "--lua-desync=fake:blob=fake_default_tls:tcp_ts=-1000:tcp_md5:repeats=6",
            ),
        ),
    ]
}
