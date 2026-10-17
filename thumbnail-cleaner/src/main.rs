use anyhow::{Context, Result};
use clap::Parser;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Parser, Debug)]
#[command(about = "Busca miniaturas pequeñas y las borra solo con confirmación explícita")]
struct Args {
    /// Disco o carpeta que se va a revisar
    root: PathBuf,
    /// Tamaño máximo de cada imagen candidata, en KB
    #[arg(long, default_value_t = 512)]
    max_kb: u64,
    /// Ancho o alto máximo de la imagen, en píxeles
    #[arg(long)]
    max_dimension: Option<u32>,
    /// Cantidad de resultados que se muestran como muestra
    #[arg(long, default_value_t = 10)]
    sample: usize,
    /// Solo cuenta los candidatos; no lista ni borra archivos
    #[arg(long)]
    count_only: bool,
    /// Cantidad de archivos por lote al borrar
    #[arg(long, default_value_t = 100)]
    batch_size: usize,
    /// Borra los candidatos encontrados después de pedir confirmación
    #[arg(long)]
    delete: bool,
    /// Borra extensiones no multimedia ni documentos (por ejemplo db, exe, gz)
    #[arg(long)]
    delete_non_media: bool,
    /// Borra carpetas vacías dentro del directorio indicado
    #[arg(long)]
    delete_empty_dirs: bool,
    /// Omite la pregunta final (requiere --delete)
    #[arg(long)]
    yes: bool,
}

fn is_image(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
        Some("jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "avif")
    )
}

fn extension(path: &Path) -> Option<String> {
    path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase)
}

fn is_protected_file(path: &Path) -> bool {
    matches!(extension(path).as_deref(), Some(
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "avif" |
        "mp4" | "mov" | "m4v" | "avi" | "mkv" | "webm" | "mp3" | "wav" | "flac" | "aac" | "m4a" |
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "rtf" | "csv" | "odt" | "ods" | "odp"
    ))
}

fn is_non_media_candidate(path: &Path) -> bool {
    matches!(extension(path).as_deref(), Some(
        "db" | "sqlite" | "sqlite3" | "exe" | "msi" | "dll" | "mui" | "bin" | "dat" | "tmp" | "cache" | "gz" | "zip" | "rar" | "7z" | "tar" | "bz2" | "xz" |
        "bak" | "old" | "crdownload" | "part" | "download" | "torrent" | "appimage" | "deb" | "rpm" |
        "dylib" | "so" | "pkg" | "jar" | "class" | "pyc" | "pyo" | "lock" | "log"
    )) && !is_protected_file(path)
}

fn confirm(prompt: &str, yes: bool) -> Result<bool> {
    if yes { return Ok(true); }
    print!("{prompt} Escribe BORRAR: ");
    io::stdout().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(answer.trim() == "BORRAR")
}

fn main() -> Result<()> {
    let args = Args::parse();
    let max_bytes = args.max_kb.saturating_mul(1024);
    anyhow::ensure!(args.batch_size > 0, "--batch-size debe ser mayor que cero");
    anyhow::ensure!(args.root.is_dir(), "no existe o no es una carpeta: {}", args.root.display());

    if args.delete_non_media {
        let files: Vec<PathBuf> = WalkDir::new(&args.root).follow_links(false).into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file() && is_non_media_candidate(entry.path()))
            .map(|entry| entry.into_path()).collect();
        println!("Archivos no multimedia/documentos encontrados: {}", files.len());
        for path in files.iter().take(args.sample) { println!("  {}", path.display()); }
        if args.count_only { return Ok(()); }
        if confirm(&format!("¿Borrar {} archivos?", files.len()), args.yes)? {
            let mut deleted = 0;
            for path in files { if std::fs::remove_file(&path).is_ok() { deleted += 1; } }
            println!("Terminó: {deleted} archivos borrados.");
        } else { println!("Cancelado; no se borró nada."); }
        return Ok(());
    }

    if args.delete_empty_dirs {
        let mut dirs: Vec<PathBuf> = WalkDir::new(&args.root).follow_links(false).into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_dir() && entry.path() != args.root)
            .map(|entry| entry.into_path()).collect();
        dirs.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
        let empty_dirs: Vec<PathBuf> = dirs.into_iter().filter(|path| {
            std::fs::read_dir(path).map(|mut entries| entries.next().is_none()).unwrap_or(false)
        }).collect();
        println!("Carpetas vacías encontradas: {}", empty_dirs.len());
        for path in empty_dirs.iter().take(args.sample) { println!("  {}", path.display()); }
        if args.count_only { return Ok(()); }
        if confirm(&format!("¿Borrar {} carpetas vacías?", empty_dirs.len()), args.yes)? {
            let mut deleted = 0;
            for path in empty_dirs { if std::fs::remove_dir(&path).is_ok() { deleted += 1; } }
            println!("Terminó: {deleted} carpetas borradas.");
        } else { println!("Cancelado; no se borró nada."); }
        return Ok(());
    }

    let mut candidates = Vec::new();
    for entry in WalkDir::new(&args.root).follow_links(false).into_iter().filter_map(Result::ok) {
        let path = entry.path();
        if entry.file_type().is_file() && is_image(path) {
            if let Ok(metadata) = entry.metadata() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_ascii_lowercase();
                let dimensions = image::image_dimensions(path).ok();
                let small_by_dimensions = args.max_dimension.is_some_and(|limit| {
                    dimensions.is_some_and(|(width, height)| width <= limit && height <= limit)
                });
                if args.max_dimension.is_none() && (metadata.len() <= max_bytes || name.contains("thumb") || name.contains("thumbnail"))
                    || small_by_dimensions
                {
                    candidates.push((path.to_path_buf(), metadata.len(), dimensions));
                }
            }
        }
    }

    // La muestra debe ser útil para inspección: primero las imágenes más pequeñas.
    candidates.sort_unstable_by_key(|(_, bytes, _)| *bytes);

    println!("Candidatos encontrados: {} (máximo {} KB)", candidates.len(), args.max_kb);
    if args.count_only {
        return Ok(());
    }
    for (path, bytes, dimensions) in candidates.iter().take(args.sample) {
        let size = dimensions.map_or_else(|| "?x?".to_string(), |(w, h)| format!("{w}x{h}"));
        println!("  {:>8.1} KB  {:>9}  {}", *bytes as f64 / 1024.0, size, path.display());
    }
    if candidates.len() > args.sample {
        println!("  ... y {} más", candidates.len() - args.sample);
    }

    if !args.delete {
        println!("\nModo muestra: no se borró nada. Usa --delete para continuar.");
        return Ok(());
    }
    let mut deleted = 0usize;
    let mut failed = 0usize;
    for (batch_number, batch) in candidates.chunks(args.batch_size).enumerate() {
        if !args.yes {
            print!("\nLote {}/{}: ¿borrar {} archivos? Escribe BORRAR: ", batch_number + 1, candidates.len().div_ceil(args.batch_size), batch.len());
            io::stdout().flush()?;
            let mut answer = String::new();
            io::stdin().read_line(&mut answer)?;
            if answer.trim() != "BORRAR" {
                println!("Lote omitido.");
                continue;
            }
        }
        for (path, _, _) in batch {
            match std::fs::remove_file(path).with_context(|| format!("no se pudo borrar {}", path.display())) {
                Ok(()) => deleted += 1,
                Err(error) => { eprintln!("{error:#}"); failed += 1; }
            }
        }
    }
    println!("Terminó: {deleted} borrados, {failed} errores.");
    Ok(())
}
