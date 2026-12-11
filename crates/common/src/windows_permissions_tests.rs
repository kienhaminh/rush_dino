use super::*;
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        AclSizeInformation, Authorization::GetSecurityInfo, EqualSid, GetAce, GetAclInformation,
        GetSecurityDescriptorControl, ACL_SIZE_INFORMATION, SE_DACL_PROTECTED,
    },
};

fn assert_private(file: &File) {
    let mut acl = std::ptr::null_mut();
    let mut descriptor = std::ptr::null_mut();
    let status = unsafe {
        GetSecurityInfo(
            file.as_raw_handle() as _,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut acl,
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    assert_eq!(status, 0);
    let mut control = 0;
    let mut revision = 0;
    assert_ne!(
        unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) },
        0
    );
    assert_ne!(control & SE_DACL_PROTECTED, 0);
    let mut info = ACL_SIZE_INFORMATION::default();
    assert_ne!(
        unsafe {
            GetAclInformation(
                acl,
                (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
                std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            )
        },
        0
    );
    assert_eq!(info.AceCount, 1);
    let mut ace = std::ptr::null_mut();
    assert_ne!(unsafe { GetAce(acl, 0, &mut ace) }, 0);
    let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
    let (_token, user) = token_user().unwrap();
    let sid = unsafe { (*(user.as_ptr().cast::<TOKEN_USER>())).User.Sid };
    assert_ne!(
        unsafe { EqualSid(std::ptr::addr_of_mut!((*ace).SidStart).cast(), sid) },
        0
    );
    assert_eq!(unsafe { (*ace).Mask }, FILE_ALL_ACCESS);
    unsafe {
        LocalFree(descriptor.cast());
    }
}

#[test]
fn credential_save_secures_existing_home_and_replacement() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("existing-home");
    std::fs::create_dir(&home).unwrap();
    let path = home.join("credentials.toml");
    std::fs::write(&path, "api_secret = 'old'\n").unwrap();
    std::fs::write(path.with_extension("tmp"), "leftover").unwrap();
    let credentials = crate::config::CredentialsConfig {
        api_secret: Some("new".into()),
        ..Default::default()
    };
    credentials.save_to_path(&path).unwrap();
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(&home)
        .unwrap();
    assert_private(&dir);
    assert_private(&File::open(&path).unwrap());
    assert_eq!(
        crate::config::CredentialsConfig::load_from_path(&path)
            .unwrap()
            .api_secret(),
        Some("new")
    );
}
