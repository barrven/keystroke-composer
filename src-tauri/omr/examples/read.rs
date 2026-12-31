//! Reads PDF files and writes MusicXML files into a folder, for trying out changes:
//! `cargo run --release -p omr --example read <folder> <file.pdf>...`

use std::path::Path;
use std::time::Instant;

fn main() {
    let mut arguments = std::env::args().skip(1);
    let folder = arguments.next().expect("the folder to write to");
    let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("models");
    let models = omr::models::Models::load(&models).expect("the models");
    for file in arguments {
        let start = Instant::now();
        let bytes = std::fs::read(&file).expect("a PDF file");
        match omr::read_pdf(bytes, &models, |_| true) {
            Ok(xml) => {
                let name = Path::new(&file).with_extension("musicxml");
                let name = name.file_name().expect("a file name");
                std::fs::write(Path::new(&folder).join(name), xml).expect("a folder to write to");
                println!("{file}: {:.1} s", start.elapsed().as_secs_f32());
            }
            Err(error) => println!("{file}: {error}"),
        }
    }
}
