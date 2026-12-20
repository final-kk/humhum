//! Provision a first pack without replacing an existing user library.
use clap::Parser;
use humhum_knowledge::Library;
use humhum_paths::{AppPaths, reject_link, scratch};
use humhum_schema::knowledge::{
    KnowledgeAction as Action, KnowledgeResponse as Reply, SearchKnowledgeArgs,
};
use std::path::PathBuf;

#[derive(Parser)]
struct Options {
    #[arg(long)]
    app_root: PathBuf,
    #[arg(long)]
    config_dir: Option<PathBuf>,
    #[arg(long)]
    pack: String,
    #[arg(long)]
    model: String,
    #[arg(long)]
    probe: String,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let opt = Options::parse();
    let paths = AppPaths::resolve(opt.config_dir.as_deref(), Some(&opt.app_root))?;
    let target = paths.knowledge();
    if target.try_exists()? {
        return Err("目标已含知识库，请在偏好设置预览并合并".into());
    }
    let staging = scratch(&paths.data)?;
    let mut staged = paths.clone();
    staged.data = staging.path().to_owned();
    let mut lib = Library::new(&staged);
    let Reply::Preview(preview) = lib.manage(
        Action::Preview {
            path: opt.pack.clone(),
        },
        &[],
    )?
    else {
        return Err("导入预览未返回".into());
    };
    lib.manage(
        Action::Import {
            path: opt.pack,
            ticket: preview.ticket,
            resolution: None,
            choices: Default::default(),
        },
        &[],
    )?;
    lib.manage(
        Action::InstallModel {
            directory: opt.model,
        },
        &[],
    )?;
    drop(lib);

    // Reopen from disk before publishing. An interrupted preparation leaves the destination untouched.
    let mut lib = Library::new(&staged);
    let status = lib.status(&[])?;
    let hits = lib.search(&SearchKnowledgeArgs {
        query: opt.probe,
        limit: Some(3),
        ..Default::default()
    })?;
    if !status.model_installed
        || status.vectors != preview.pack.entries
        || hits.notice.is_some()
        || hits.hits.is_empty()
    {
        return Err("知识库首次安装自检失败".into());
    }
    drop(lib);
    reject_link(&paths.data)?;
    let source = staged.knowledge();
    reject_link(&source)?;
    if source.parent() != Some(staging.path())
        || target.parent() != Some(paths.data.as_path())
        || target.try_exists()?
    {
        return Err("安装目标已变化".into());
    }
    std::fs::rename(source, &target)?;
    staging.close()?;
    println!(
        "{}",
        serde_json::json!({"path":target,"pack":preview.pack,"vectors":status.vectors,"database_bytes":status.db_bytes,"probe":hits.hits.iter().map(|item|&item.title).collect::<Vec<_>>()})
    );
    Ok(())
}
