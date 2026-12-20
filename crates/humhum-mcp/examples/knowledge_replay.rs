//! Run the real Agent entry points against a private copy of a plugin cache.
//! No project, user configuration, plugin process or audio device is required.
use clap::Parser;
use humhum_api::HumhumClient;
use humhum_daemon::{DaemonConfig, start_server};
use humhum_mcp::dispatch_tool;
use humhum_schema::knowledge::{KnowledgeAction as Action, KnowledgeResponse as Reply};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Parser)]
struct Options {
    #[arg(long)]
    cache: PathBuf,
    #[arg(long)]
    app_root: PathBuf,
    #[arg(long)]
    model: PathBuf,
    #[arg(long)]
    pack: PathBuf,
    #[arg(long)]
    noise: Option<PathBuf>,
    #[arg(long, default_value_t = 10)]
    rounds: usize,
}

async fn import(client: &mut HumhumClient, file: &Path) -> Result<()> {
    let path = file.to_str().ok_or("expected UTF-8 path")?.to_owned();
    let start = Instant::now();
    let Reply::Preview(p) = client
        .manage_knowledge(&Action::Preview { path: path.clone() })
        .await?
    else {
        return Err("expected preview".into());
    };
    println!(
        "{}",
        json!({"preview":p.pack,"matched":p.matched,"ms":start.elapsed().as_millis()})
    );
    let start = Instant::now();
    let status = client
        .manage_knowledge(&Action::Import {
            path,
            ticket: p.ticket,
            resolution: None,
            choices: Default::default(),
        })
        .await?;
    println!(
        "{}",
        json!({"installed":status,"ms":start.elapsed().as_millis()})
    );
    Ok(())
}

fn timing(mut samples: Vec<f64>) -> Value {
    samples.sort_by(f64::total_cmp);
    let n = samples.len();
    json!({"calls":n,"median_ms":(samples[n/2]+samples[(n-1)/2])/2.,"p95_ms":samples[(95*n).div_ceil(100)-1],
           "mean_ms":samples.iter().sum::<f64>()/n as f64,"max_ms":samples[n-1]})
}

async fn replay(client: &mut HumhumClient, stage: &str, rounds: usize) -> Result<Vec<Value>> {
    let cases = [
        json!({"query":"piano"}),
        json!({"category":"keys"}),
        json!({"query":"The Grandeur"}),
        json!({"query":"贝斯"}),
        json!({"query":"电吉他"}),
        json!({"query":"鼓组"}),
        json!({"query":"弦乐"}),
        json!({"query":"Massive"}),
        json!({"query":"深夜温暖柔和的钢琴"}),
        json!({"query":"慢起音的铺底","plugin":"Massive X"}),
        json!({"query":"独奏小提琴"}),
        json!({"query":"三角钢琴"}),
        json!({"query":"pad","plugin":"Massive X"}),
        json!({"query":"大提琴"}),
        json!({"query":"reverb","plugin":"Raum"}),
        json!({"query":"低音提琴"}),
        json!({"query":"弦乐组","category":"strings"}),
        json!({"query":"钢琴"}),
        json!({"query":"bass"}),
        json!({"query":"guitar"}),
        json!({"query":"drum"}),
        json!({"query":"慢起音铺底","plugin":"Massive"}),
        json!({"query":"柔和","category":"keys"}),
        json!({"query":"深夜独奏 温暖克制"}),
        json!({"query":"独奏弦乐","plugin":"Kontakt 8"}),
        json!({"query":"铜管"}),
        json!({"query":"人声合唱"}),
        json!({"query":"电钢琴"}),
        json!({"query":"木吉他"}),
        json!({"query":"木管"}),
        json!({"query":"中提琴"}),
        json!({"query":"立式钢琴"}),
        json!({"query":"warm acoustic piano"}),
        json!({"query":"有空气感的氛围音色"}),
        json!({"query":"混响","plugin":"Raum"}),
    ];
    let mut results = Vec::new();
    for args in &cases {
        let mut args = args.clone();
        args["limit"] = json!(5);
        let start = Instant::now();
        let reply = dispatch_tool(client, "search_instruments", args.clone()).await?;
        let ms = start.elapsed().as_secs_f64() * 1000.;
        let names = reply["instruments"]
            .as_array()
            .ok_or("missing sounds")?
            .iter()
            .map(|v| {
                format!(
                    "{} @ {}",
                    v["name"].as_str().unwrap_or(""),
                    v["plugin"].as_str().unwrap_or("")
                )
            })
            .collect::<Vec<_>>();
        println!(
            "{}",
            json!({"stage":stage,"query":args,"ms":ms,"total":reply["total"],"names":names,"diagnostics":reply["diagnostics"]})
        );
        let ids: Vec<_> = reply["instruments"]
            .as_array()
            .ok_or("missing sounds")?
            .iter()
            .map(|h| h["id"].clone())
            .collect();
        if args["query"] == "The Grandeur" && matches!(stage, "hybrid" | "noise" | "restarted") {
            let result = dispatch_tool(
                client,
                "search_knowledge",
                json!({"query":ids.first().ok_or("The Grandeur is missing")?}),
            )
            .await?;
            println!("{}", json!({"stage":stage, "local_id_lookup":result}));
            if result["hits"][0]["title"] != "The Grandeur" {
                return Err("wrong local knowledge mapping".into());
            }
        }
        if matches!(stage, "hybrid" | "noise" | "restarted" | "restored")
            && reply["diagnostics"].as_array().is_some_and(|xs| {
                xs.iter().any(|d| {
                    let s = d["message"].as_str().unwrap_or_default();
                    s.contains("知识库检索不可用") || s.contains("BM25")
                })
            })
        {
            return Err("expected live semantic retrieval".into());
        }
        results.push(json!(ids));
    }
    for q in [
        "人声停顿处如何编配弦乐",
        "如何让贝斯配合底鼓",
        "慢起音的合成器铺底",
        "深夜的钢琴伴奏",
        "How do I fit a countermelody between sung lines?",
        "怎样避免低频乐器互相打架？",
        "怎样比较毛毡琴和三角琴？",
        "How to avoid overlapping release tails during chord changes?",
    ] {
        let result = dispatch_tool(
            client,
            "search_knowledge",
            json!({"query":q,"kind":"guide","limit":2}),
        )
        .await?;
        println!("{}", json!({"stage":stage,"guide":q,"result":result}));
    }
    if rounds > 0 {
        let mut values = Vec::new();
        let mut knowledge = Vec::new();
        for _ in 0..rounds {
            for a in &cases {
                let Some(query) = a["query"].as_str() else {
                    continue;
                };
                let mut a = a.clone();
                a["limit"] = json!(5);
                let start = Instant::now();
                dispatch_tool(client, "search_instruments", a).await?;
                values.push(start.elapsed().as_secs_f64() * 1000.);
                let start = Instant::now();
                dispatch_tool(client, "search_knowledge", json!({"query":query,"limit":5})).await?;
                knowledge.push(start.elapsed().as_secs_f64() * 1000.);
            }
        }
        println!(
            "{}",
            json!({"stage":stage,"instruments":timing(values),"knowledge":timing(knowledge)})
        );
    }
    Ok(results)
}

#[tokio::main]
async fn main() -> Result<()> {
    let options = Options::parse();
    let dir = tempfile::tempdir()?;
    let cache = dir.path().join("cache");
    std::fs::create_dir_all(&cache)?;
    for name in ["vst3.json", "instruments"] {
        humhum_paths::copy_tree(&options.cache.join(name), &cache.join(name))?;
    }
    let cfg = DaemonConfig {
        addr: "127.0.0.1:0".into(),
        headless: true,
        config_dir: Some(dir.path().into()),
        app_root: Some(options.app_root),
        ..Default::default()
    };
    let server = start_server(cfg.clone()).await?;
    let mut client = HumhumClient::connect(&server.bound_addr.to_string()).await?;
    let before = replay(&mut client, "baseline", options.rounds.min(4)).await?;
    if before
        .iter()
        .all(|v| v.as_array().is_none_or(Vec::is_empty))
    {
        return Err("no catalog available".into());
    }
    import(&mut client, &options.pack).await?;
    replay(&mut client, "bm25", options.rounds.min(4)).await?;
    let start = Instant::now();
    let status = client
        .manage_knowledge(&Action::InstallModel {
            directory: options
                .model
                .to_str()
                .ok_or("expected UTF-8 model path")?
                .into(),
        })
        .await?;
    println!(
        "{}",
        json!({"model":status,"ms":start.elapsed().as_millis()})
    );
    let clean = replay(&mut client, "hybrid", options.rounds).await?;
    drop(client);
    server.shutdown().await;
    let server = start_server(cfg).await?;
    let mut client = HumhumClient::connect(&server.bound_addr.to_string()).await?;
    let restarted = replay(&mut client, "restarted", 0).await?;
    if restarted != clean {
        return Err("restart changed search results".into());
    }
    let probe = dispatch_tool(
        &mut client,
        "search_knowledge",
        json!({"query":"The Grandeur","kind":"instrument","limit":1}),
    )
    .await?;
    let id = serde_json::from_value(probe["hits"][0]["id"].clone())?;
    let Reply::Detail(d) = client.manage_knowledge(&Action::Detail { id }).await? else {
        return Err("detail missing".into());
    };
    let mut local = d.current.clone();
    local.aliases.push("hkbcorrectiontest".into());
    client
        .manage_knowledge(&Action::Edit {
            id,
            revision: d.revision,
            text: local,
        })
        .await?;
    let corrected = dispatch_tool(
        &mut client,
        "search_instruments",
        json!({"query":"hkbcorrectiontest","limit":1}),
    )
    .await?;
    if corrected["instruments"][0]["name"] != "The Grandeur" {
        return Err("local edit was not indexed".into());
    }
    let Reply::Detail(updated) = client.manage_knowledge(&Action::Detail { id }).await? else {
        return Err("edit disappeared".into());
    };
    client
        .manage_knowledge(&Action::Edit {
            id,
            revision: updated.revision,
            text: d.original,
        })
        .await?;
    println!(
        "{}",
        json!({"restart":true,"corrected":corrected["instruments"][0]["name"]})
    );
    client.manage_knowledge(&Action::RemoveModel).await?;
    let lexical = dispatch_tool(
        &mut client,
        "search_knowledge",
        json!({"query":"The Grandeur","limit":1}),
    )
    .await?;
    if !lexical["notice"]
        .as_str()
        .is_some_and(|s| s.contains("BM25"))
        || lexical["hits"][0]["title"] != "The Grandeur"
    {
        return Err("model removal did not preserve lexical search".into());
    }
    client
        .manage_knowledge(&Action::InstallModel {
            directory: options
                .model
                .to_str()
                .ok_or("expected UTF-8 model path")?
                .into(),
        })
        .await?;
    println!("{}", json!({"model_reinstall":true}));
    if let Some(noise) = options.noise {
        import(&mut client, &noise).await?;
        let mixed = replay(&mut client, "noise", options.rounds).await?;
        let status = client
            .manage_knowledge(&Action::RemovePack {
                pack: "test.humhum.noise".into(),
                version: "1.0.0".into(),
            })
            .await?;
        let restored = replay(&mut client, "restored", 0).await?;
        println!(
            "{}",
            json!({"after_cleanup":status,"same_top1":clean.iter().zip(&mixed).filter(|(a,b)|a[0]==b[0]).count(),"same_top5":clean.iter().zip(&mixed).filter(|(a,b)|a==b).count(),"queries":clean.len(),"restored":restored==clean})
        );
        if restored != clean {
            return Err("cleanup changed the clean search results".into());
        }
    }
    drop(client);
    server.shutdown().await;
    dir.close()?;
    Ok(())
}
