fn main() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let ld = if let Ok(sdk) = std::env::var("COS_SDK") {
        format!("{sdk}/support/user.ld")
    } else if std::path::Path::new(&format!("{manifest_dir}/../../../cos-sdk/support/user.ld")).exists() {
        format!("{manifest_dir}/../../../cos-sdk/support/user.ld")
    } else {
        format!("{manifest_dir}/../../deps/cos-sdk/support/user.ld")
    };
    println!("cargo:rustc-link-arg=-T{ld}");
    println!("cargo:rerun-if-changed={ld}");
}
