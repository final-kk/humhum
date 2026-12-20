use humhum_vocal::{WorkerReply, WorkerRequest, diffsinger::Engine};
use std::{
    env,
    io::{self, BufRead, Write},
    path::PathBuf,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let library = env::var_os("HUMHUM_ORT_DLL")
        .map(PathBuf::from)
        .unwrap_or(env::current_exe()?.with_file_name("onnxruntime.dll"));
    let mut engine = Engine::new(&library).map_err(io::Error::other)?;
    let mut stdout = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let result = serde_json::from_str::<WorkerRequest>(&line)
            .map_err(|err| err.to_string())
            .and_then(|request| engine.render(&request));
        let reply = match result {
            Ok(render) => WorkerReply {
                render: Some(render),
                error: None,
            },
            Err(error) => WorkerReply {
                render: None,
                error: Some(error),
            },
        };
        serde_json::to_writer(&mut stdout, &reply)?;
        writeln!(stdout)?;
        stdout.flush()?;
    }
    Ok(())
}
