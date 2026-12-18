use std::path::PathBuf;

use anyhow::{Result, anyhow, bail};
use xunji_core::{db, indexer, search};

fn main() {
    if let Err(error) = run() {
        eprintln!("错误：{error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut db_path = std::env::var_os("XUNJI_DB")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("xunji-dev.db"));
    let mut positional: Vec<String> = Vec::new();
    let mut arguments = std::env::args().skip(1);

    while let Some(argument) = arguments.next() {
        if argument == "--db" {
            let value = arguments
                .next()
                .ok_or_else(|| anyhow!("--db 后面缺少数据库路径"))?;
            db_path = PathBuf::from(value);
        } else {
            positional.push(argument);
        }
    }

    let Some(command) = positional.first() else {
        bail!(
            "用法：\n  xunji-cli [--db PATH] index <文件夹>...\n  xunji-cli [--db PATH] search <关键词>\n  xunji-cli [--db PATH] stats"
        );
    };

    match command.as_str() {
        "index" => {
            let roots = &positional[1..];
            if roots.is_empty() {
                bail!("用法：xunji-cli index <文件夹>...");
            }
            let conn = db::open(&db_path)?;
            for root in roots {
                let normalized = db::normalize_input_dir(root)?;
                db::add_root(&conn, &normalized)?;
                println!("已添加索引目录：{normalized}");
            }
            drop(conn);

            let mut conn = db::open(&db_path)?;
            let mut last_scan = 0usize;
            let mut last_index = 0usize;
            let summary = indexer::index_all_roots(&mut conn, &mut |progress| {
                if progress.phase == "scanning" {
                    if progress.processed_files >= last_scan + 500 {
                        last_scan = progress.processed_files;
                        eprintln!("扫描中：已发现 {} 个可索引文件", progress.processed_files);
                    }
                } else if progress.processed_files >= last_index + 10
                    || progress.processed_files == progress.total_files
                {
                    last_index = progress.processed_files;
                    eprintln!(
                        "索引 {}/{}：{}",
                        progress.processed_files,
                        progress.total_files,
                        progress.current_file.unwrap_or_default()
                    );
                }
            })?;
            println!("{}", serde_json::to_string_pretty(&summary)?);
        }
        "search" => {
            let query = positional[1..].join(" ");
            if query.trim().is_empty() {
                bail!("用法：xunji-cli search <关键词>");
            }
            let conn = db::open(&db_path)?;
            let results = search::search_files(&conn, &query, 30)?;
            println!("{}", serde_json::to_string_pretty(&results)?);
        }
        "stats" => {
            let conn = db::open(&db_path)?;
            println!("{}", serde_json::to_string_pretty(&db::stats(&conn)?)?);
        }
        other => bail!("未知命令：{other}"),
    }
    Ok(())
}
