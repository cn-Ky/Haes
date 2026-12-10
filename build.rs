fn main() {
    // Windows: exe dosyasına uygulama ikonunu göm
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Haes");
        res.set("FileDescription", "Haes - canlı beatmaker");
        res.compile().expect("Windows kaynakları derlenemedi");
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
}
