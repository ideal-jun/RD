fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=rd.rc");
        println!("cargo:rerun-if-changed=../../assets/RD.ico");
        embed_resource::compile("rd.rc", embed_resource::NONE)
            .manifest_required()
            .expect("cannot embed RD icon");
    }
}
