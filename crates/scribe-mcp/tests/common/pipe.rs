//! Pipes the tests make themselves.

use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows::core::HSTRING;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};

/// This account's SID, from Windows' own tool and not from the code under
/// test.
pub fn this_account() -> String {
    let output = std::process::Command::new(r"C:\Windows\System32\whoami.exe")
        .args(["/user", "/fo", "csv", "/nh"])
        .output()
        .unwrap();
    let line = String::from_utf8_lossy(&output.stdout);
    let sid = line.trim().rsplit(',').next().unwrap().trim_matches('"');
    assert!(sid.starts_with("S-1-"), "{line}");
    sid.to_string()
}

/// The descriptor the design gives Scribe's pipe.
pub fn scribes_descriptor(account: &str) -> String {
    format!("O:{account}D:P(A;;GA;;;{account})(A;;GA;;;SY)")
}

/// A pipe with the descriptor `sddl`. Needs a tokio runtime.
pub fn create(
    options: &mut ServerOptions,
    name: &str,
    sddl: &str,
) -> std::io::Result<NamedPipeServer> {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &HSTRING::from(sddl),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
        .unwrap();
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        let server =
            options.create_with_security_attributes_raw(name, (&raw mut attributes).cast());
        let _ = LocalFree(HLOCAL(descriptor.0));
        server
    }
}
