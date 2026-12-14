fn main() {
    // Windows runners host this build and embed the icon into the executable.
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/icon.ico");
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/icon.ico");
        resource.set("ProductName", "iptables-config-tool");
        resource.set("FileDescription", "iptables-config-tool");
        resource.set("LegalCopyright", "SIL OFL font · MIT software");
        if let Err(error) = resource.compile() {
            panic!("failed to embed the Windows icon: {error}");
        }
    }
}
