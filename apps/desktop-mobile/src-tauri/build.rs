fn main() {
    println!("cargo:rerun-if-changed=../../web-console/dist");
    tauri_build::build();
}
