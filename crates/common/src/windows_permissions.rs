//! Private Windows ACLs for runtime state and credential files.
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
};
use windows_sys::Win32::{
    Foundation::{GENERIC_READ, GENERIC_WRITE},
    Security::{
        ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, AddAccessAllowedAceEx,
        Authorization::{SE_FILE_OBJECT, SetSecurityInfo},
        CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION, GetLengthSid, GetTokenInformation,
        InitializeAcl, OBJECT_INHERIT_ACE, PROTECTED_DACL_SECURITY_INFORMATION, TOKEN_QUERY,
        TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{
        FILE_ALL_ACCESS, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, READ_CONTROL, WRITE_DAC,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

fn token_user() -> io::Result<(OwnedHandle, Vec<usize>)> {
    let mut token = std::ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = unsafe { OwnedHandle::from_raw_handle(token as _) };
    let mut needed = 0;
    unsafe {
        GetTokenInformation(
            token.as_raw_handle() as _,
            TokenUser,
            std::ptr::null_mut(),
            0,
            &mut needed,
        )
    };
    if needed == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0usize; (needed as usize).div_ceil(std::mem::size_of::<usize>())];
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle() as _,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok((token, buffer))
}

fn private_acl(file: &File, directory: bool) -> io::Result<()> {
    let (_token, user) = token_user()?;
    let user = unsafe { &*(user.as_ptr().cast::<TOKEN_USER>()) };
    let sid = user.User.Sid;
    let sid_size = unsafe { GetLengthSid(sid) } as usize;
    if sid_size == 0 {
        return Err(io::Error::last_os_error());
    }
    let acl_size = std::mem::size_of::<ACL>() + std::mem::size_of::<ACCESS_ALLOWED_ACE>()
        - std::mem::size_of::<u32>()
        + sid_size;
    let mut storage = vec![0usize; acl_size.div_ceil(std::mem::size_of::<usize>())];
    let acl = storage.as_mut_ptr().cast::<ACL>();
    if unsafe { InitializeAcl(acl, acl_size as u32, ACL_REVISION) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let inheritance = if directory {
        CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE
    } else {
        0
    };
    if unsafe { AddAccessAllowedAceEx(acl, ACL_REVISION, inheritance, FILE_ALL_ACCESS, sid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let status = unsafe {
        SetSecurityInfo(
            file.as_raw_handle() as _,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            acl,
            std::ptr::null(),
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    Ok(())
}

fn reject_reparse(file: &File, directory: bool) -> io::Result<()> {
    let meta = file.metadata()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || (directory && !meta.is_dir())
        || (!directory && !meta.is_file())
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "private path is a reparse point or has an unexpected type",
        ));
    }
    Ok(())
}

pub(crate) fn secure_directory(path: &Path) -> io::Result<()> {
    let dir = OpenOptions::new()
        .read(true)
        .access_mode(READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    reject_reparse(&dir, true)?;
    private_acl(&dir, true)
}

pub(crate) fn secure_existing_file(path: &Path) -> io::Result<()> {
    let file = OpenOptions::new()
        .read(true)
        .access_mode(READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    secure_file(&file)
}

pub(crate) fn credential_file_options(options: &mut OpenOptions) {
    options
        .access_mode(GENERIC_READ | GENERIC_WRITE | READ_CONTROL | WRITE_DAC)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
}

pub(crate) fn secure_file(file: &File) -> io::Result<()> {
    reject_reparse(file, false)?;
    private_acl(file, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            ACL_SIZE_INFORMATION, AclSizeInformation, Authorization::GetSecurityInfo, EqualSid,
            GetAce, GetAclInformation, GetSecurityDescriptorControl, SE_DACL_PROTECTED,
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
}
