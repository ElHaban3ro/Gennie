use std::{env, fs, io, path::Path, process::Command};

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=web/src");
    for file in [
        "index.html",
        "package.json",
        "package-lock.json",
        "tsconfig.json",
        "vite.config.ts",
    ] {
        println!("cargo:rerun-if-changed=web/{file}");
    }

    let out = env::var_os("OUT_DIR").expect("Cargo define OUT_DIR");
    let out = Path::new(&out);
    let stage = out.join("web");
    fs::create_dir_all(&stage)?;
    let lock = fs::read("web/package-lock.json")?;
    let installed = stage.join(".npm-lock");
    for file in [
        "index.html",
        "package.json",
        "package-lock.json",
        "tsconfig.json",
        "vite.config.ts",
    ] {
        fs::copy(Path::new("web").join(file), stage.join(file))?;
    }
    if stage.join("src").exists() {
        fs::remove_dir_all(stage.join("src"))?;
    }
    copy_sources(Path::new("web/src"), &stage.join("src"))?;

    if fs::read(&installed).ok().as_ref() != Some(&lock) || !stage.join("node_modules").is_dir() {
        npm(
            &stage,
            &["ci", "--ignore-scripts", "--no-audit", "--no-fund"],
        )?;
        fs::write(installed, lock)?;
    }
    npm(&stage, &["run", "build"])?;

    let dist = stage.join("dist");
    let mut assets = vec!["index.html".to_string()];
    for entry in fs::read_dir(dist.join("assets"))? {
        let name = entry?
            .file_name()
            .into_string()
            .expect("Nombre UTF-8 de Vite");
        assets.push(format!("assets/{name}"));
    }
    assets.sort_unstable();
    let mut source = String::from("match path {\n");
    for asset in assets {
        source.push_str(&format!(
            "{asset:?} => Some(include_bytes!(concat!(env!(\"OUT_DIR\"), \"/web/dist/\", {asset:?}))),\n"
        ));
    }
    source.push_str("_ => None,\n}\n");
    fs::write(out.join("assets.rs"), source)
}

fn copy_sources(from: &Path, into: &Path) -> io::Result<()> {
    fs::create_dir_all(into)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = into.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_sources(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn npm(directory: &Path, args: &[&str]) -> io::Result<()> {
    #[cfg(windows)]
    let command = "npm.cmd";
    #[cfg(not(windows))]
    let command = "npm";

    let status = Command::new(command)
        .current_dir(directory)
        .args(args)
        .status()
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("El dashboard necesita Node.js y npm para compilar: {error}"),
            )
        })?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "npm {} terminó con {status}",
            args.join(" ")
        )))
    }
}
