//! OS-specific volume discovery, physical block allocation, cloud-placeholder detection,
//! APFS clone/hardlink metadata, and macOS `getattrlistbulk` directory enumeration.

use std::fs::Metadata;
use std::path::{Path, PathBuf};
use sysinfo::Disks;

/// macOS BSD file flag indicating an evicted cloud placeholder (iCloud, Dropbox, OneDrive File Provider).
#[cfg(target_os = "macos")]
pub const SF_DATALESS: u32 = 0x4000_0000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredVolume {
    pub name: String,
    pub mount_point: PathBuf,
    pub fs_type: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub is_removable: bool,
    pub is_boot: bool,
    pub device_id: u64,
}

impl DiscoveredVolume {
    pub fn used_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.available_bytes)
    }

    pub fn used_fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.used_bytes() as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
        }
    }
}

const PSEUDO_FS: &[&str] = &[
    "devfs",
    "autofs",
    "tmpfs",
    "devtmpfs",
    "proc",
    "sysfs",
    "cgroup",
    "cgroup2",
    "overlay",
    "squashfs",
    "nullfs",
    "ramfs",
    "efivarfs",
    "fuse.portal",
    "securityfs",
    "tracefs",
    "debugfs",
];

fn should_ignore_mount(mount_str: &str, fs_lower: &str) -> bool {
    if PSEUDO_FS.contains(&fs_lower) {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        if mount_str.starts_with("/System/Volumes/")
            || mount_str == "/Volumes/Recovery"
            || mount_str.starts_with("/private/var/vm")
            || mount_str.starts_with("/Volumes/.timemachine")
            || mount_str.starts_with("/Volumes/com.apple.TimeMachine")
        {
            return true;
        }
    }
    #[cfg(target_os = "linux")]
    {
        if mount_str.starts_with("/snap/")
            || mount_str.starts_with("/run/")
            || mount_str.starts_with("/proc")
            || mount_str.starts_with("/sys")
            || mount_str.starts_with("/dev")
        {
            return true;
        }
    }
    false
}

/// Enumerates all mounted physical/network storage volumes suitable for scanning and storage management.
pub fn discover_volumes() -> Vec<DiscoveredVolume> {
    let disks = Disks::new_with_refreshed_list();
    let mut out: Vec<DiscoveredVolume> = Vec::new();

    for d in disks.list() {
        let mount = d.mount_point().to_path_buf();
        let mount_str = mount.to_string_lossy();
        let fs_type = d.file_system().to_string_lossy().into_owned();
        let fs_lower = fs_type.to_ascii_lowercase();
        if d.total_space() == 0 || should_ignore_mount(&mount_str, &fs_lower) {
            continue;
        }
        #[cfg(target_os = "macos")]
        if mount != Path::new("/") && is_macos_nobrowse_mount(&mount) {
            continue;
        }
        if out.iter().any(|v| v.mount_point == mount) {
            continue;
        }
        let is_boot = mount == Path::new("/") || mount_str.eq_ignore_ascii_case("C:\\");
        let mut name = d.name().to_string_lossy().into_owned();
        if name.is_empty() || name.starts_with("/dev/") {
            name = if is_boot {
                "Macintosh HD".to_string()
            } else {
                mount
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| mount_str.into_owned())
            };
        }
        let (mut total, mut avail) = (d.total_space(), d.available_space());
        if let Some((t, a)) = query_volume_space(&mount) {
            total = t;
            avail = a.min(t);
        }
        let device_id = device_id_of(&mount).unwrap_or(0);
        out.push(DiscoveredVolume {
            name,
            mount_point: mount,
            fs_type,
            total_bytes: total,
            available_bytes: avail,
            is_removable: d.is_removable(),
            is_boot,
            device_id,
        });
    }

    // On macOS, cross-check `getmntinfo` so network/FUSE/external mounts omitted by `sysinfo` still appear.
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CStr;
        let mut mounts: *mut libc::statfs = std::ptr::null_mut();
        let count = unsafe { libc::getmntinfo(&mut mounts, libc::MNT_NOWAIT) };
        if count > 0 && !mounts.is_null() {
            let slice = unsafe { std::slice::from_raw_parts(mounts, count as usize) };
            for m in slice {
                let mount_c = unsafe { CStr::from_ptr(m.f_mntonname.as_ptr()) };
                let fs_c = unsafe { CStr::from_ptr(m.f_fstypename.as_ptr()) };
                let mount_str = mount_c.to_string_lossy();
                let fs_type = fs_c.to_string_lossy().into_owned();
                let fs_lower = fs_type.to_ascii_lowercase();
                if should_ignore_mount(&mount_str, &fs_lower) {
                    continue;
                }
                if mount_str != "/" && (m.f_flags & (libc::MNT_DONTBROWSE as u32) != 0) {
                    continue;
                }
                let mount = PathBuf::from(mount_str.as_ref());
                if out.iter().any(|v| v.mount_point == mount) {
                    continue;
                }
                let Some((total, avail)) = query_volume_space(&mount) else {
                    continue;
                };
                if total == 0 {
                    continue;
                }
                let is_boot = mount == Path::new("/");
                let name = if is_boot {
                    "Macintosh HD".to_string()
                } else {
                    mount
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| mount_str.into_owned())
                };
                let is_removable = (m.f_flags & libc::MNT_LOCAL as u32 == 0) || !is_boot;
                let device_id = device_id_of(&mount).unwrap_or(0);
                out.push(DiscoveredVolume {
                    name,
                    mount_point: mount,
                    fs_type,
                    total_bytes: total,
                    available_bytes: avail,
                    is_removable,
                    is_boot,
                    device_id,
                });
            }
        }
    }

    out.sort_by(|a, b| {
        b.is_boot
            .cmp(&a.is_boot)
            .then_with(|| a.is_removable.cmp(&b.is_removable))
            .then_with(|| a.mount_point.cmp(&b.mount_point))
    });
    out
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

pub fn device_id_of(path: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(path).ok().map(|m| m.dev())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Some(0)
    }
}

#[cfg(target_os = "macos")]
fn is_macos_nobrowse_mount(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return false;
    }
    (st.f_flags & (libc::MNT_DONTBROWSE as u32)) != 0
}

/// Returns `(total_bytes, available_bytes)` for the filesystem hosting `path`.
/// Uses 64-bit `statfs` on macOS so multi-terabyte (> 4 TiB) APFS/SMB/exFAT volumes never wrap 32-bit `fsblkcnt_t`.
pub fn query_volume_space(path: &Path) -> Option<(u64, u64)> {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let c = CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
            return None;
        }
        let bsize = (st.f_bsize as u64).max(1);
        let total = st.f_blocks.saturating_mul(bsize);
        let avail = st.f_bavail.saturating_mul(bsize).min(total);
        Some((total, avail))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let c = CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
            return None;
        }
        let block = if st.f_frsize > 0 { st.f_frsize as u64 } else { st.f_bsize as u64 };
        Some(((st.f_blocks as u64).saturating_mul(block), (st.f_bavail as u64).saturating_mul(block)))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

pub fn is_volume_root(path: &Path) -> bool {
    if path.parent().is_none() {
        return true;
    }
    #[cfg(unix)]
    {
        match (device_id_of(path), path.parent().and_then(device_id_of)) {
            (Some(a), Some(b)) => a != b,
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Device IDs belonging to the same logical volume as `root`.
/// On macOS, `/` and `/System/Volumes/Data` form one firmlinked startup disk.
pub fn allowed_devices_for_root(root: &Path) -> Vec<u64> {
    let mut devs = Vec::new();
    if let Some(d) = device_id_of(root) {
        devs.push(d);
    }
    #[cfg(target_os = "macos")]
    if root == Path::new("/") {
        if let Some(data_dev) = device_id_of(Path::new("/System/Volumes/Data")) {
            if !devs.contains(&data_dev) {
                devs.push(data_dev);
            }
        }
    }
    devs
}

/// Sub-paths that should not be descended into when scanning `root` to prevent firmlink or pseudo-fs loops.
pub fn skip_subpaths_for_root(root: &Path) -> Vec<PathBuf> {
    let mut skip = Vec::new();
    #[cfg(target_os = "macos")]
    if root == Path::new("/") {
        // `/System/Volumes/Data` is already exposed through firmlinks (`/Users`, `/Applications`, `/Library`, etc.)
        skip.push(PathBuf::from("/System/Volumes/Data"));
        skip.push(PathBuf::from("/dev"));
    }
    #[cfg(target_os = "linux")]
    if root == Path::new("/") {
        for p in ["/proc", "/sys", "/dev", "/run", "/snap"] {
            skip.push(PathBuf::from(p));
        }
    }
    let _ = root;
    skip
}

/// Queries named APFS sibling container volumes (VM, Preboot, Update, Recovery) sharing `root`'s pool.
pub fn query_hidden_volume_parts(root: &Path) -> Vec<(String, u64)> {
    #[allow(unused_mut)]
    let mut parts: Vec<(String, u64)> = Vec::new();
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CStr;
        let apfs_container = |m: &libc::statfs| -> Option<String> {
            let fs = unsafe { CStr::from_ptr(m.f_fstypename.as_ptr()) }.to_string_lossy();
            if fs != "apfs" {
                return None;
            }
            let from = unsafe { CStr::from_ptr(m.f_mntfromname.as_ptr()) }.to_string_lossy();
            let rest = from.strip_prefix("/dev/disk")?;
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            (!digits.is_empty()).then_some(digits)
        };

        let scanned_devs = allowed_devices_for_root(root);
        let mut mounts: *mut libc::statfs = std::ptr::null_mut();
        let n = unsafe { libc::getmntinfo(&mut mounts, libc::MNT_NOWAIT) };
        let slice = if n > 0 && !mounts.is_null() {
            unsafe { std::slice::from_raw_parts(mounts, n as usize) }
        } else {
            &[]
        };

        let root_container = slice
            .iter()
            .find(|m| {
                let on = unsafe { CStr::from_ptr(m.f_mntonname.as_ptr()) }.to_bytes();
                on == root.as_os_str().as_encoded_bytes()
            })
            .and_then(apfs_container);

        for m in slice {
            if root_container.is_none() || apfs_container(m) != root_container {
                continue;
            }
            let mnt_c = unsafe { CStr::from_ptr(m.f_mntonname.as_ptr()) };
            let mnt_path = Path::new(std::str::from_utf8(mnt_c.to_bytes()).unwrap_or(""));
            if device_id_of(mnt_path).is_none_or(|d| scanned_devs.contains(&d)) {
                continue;
            }
            #[repr(C, packed)]
            struct VolSpaceAttr {
                length: u32,
                space_used: u64,
            }
            let mut attr = libc::attrlist {
                bitmapcount: libc::ATTR_BIT_MAP_COUNT,
                reserved: 0,
                commonattr: 0,
                volattr: libc::ATTR_VOL_INFO | libc::ATTR_VOL_SPACEUSED,
                dirattr: 0,
                fileattr: 0,
                forkattr: 0,
            };
            let mut val = VolSpaceAttr { length: 0, space_used: 0 };
            let rc = unsafe {
                libc::getattrlist(
                    mnt_c.as_ptr(),
                    &mut attr as *mut _ as *mut libc::c_void,
                    &mut val as *mut _ as *mut libc::c_void,
                    std::mem::size_of::<VolSpaceAttr>(),
                    0,
                )
            };
            if rc == 0 {
                if let Some(vol_name) = mnt_path.file_name() {
                    let bytes = val.space_used;
                    if bytes > 0 {
                        parts.push((format!("APFS {} volume", vol_name.to_string_lossy()), bytes));
                    }
                }
            }
        }
    }
    let _ = root;
    parts
}

#[cfg(target_os = "macos")]
#[inline]
pub fn is_dataless_metadata(md: &Metadata) -> bool {
    use std::os::darwin::fs::MetadataExt;
    md.st_flags() & SF_DATALESS != 0
}

#[cfg(not(target_os = "macos"))]
#[inline]
pub fn is_dataless_metadata(_md: &Metadata) -> bool {
    false
}

/// Queries macOS LaunchServices / Finder `com.apple.lastuseddate#PS` extended attribute (Unix seconds),
/// and for `.app` bundles also checks `ATTR_CMN_ADDEDTIME` so freshly installed apps aren't misflagged.
pub fn query_macos_last_used_timestamp(path: &Path, is_app_bundle: bool) -> Option<i64> {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        const XATTR_NAME: &[u8] = b"com.apple.lastuseddate#PS\0";
        let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut best: Option<i64> = None;

        let mut raw = [0u8; 16];
        let n = unsafe {
            libc::getxattr(
                c_path.as_ptr(),
                XATTR_NAME.as_ptr() as *const libc::c_char,
                raw.as_mut_ptr() as *mut libc::c_void,
                raw.len(),
                0,
                libc::XATTR_NOFOLLOW,
            )
        };
        if n >= 8 {
            let secs = i64::from_le_bytes(raw[0..8].try_into().unwrap());
            if secs > 0 {
                best = Some(secs);
            }
        }

        if is_app_bundle {
            const ATTR_CMN_ADDEDTIME: u32 = 0x1000_0000;
            #[repr(C, packed)]
            struct AddedTimeBuf {
                length: u32,
                tv_sec: i64,
                tv_nsec: i64,
            }
            let mut al = libc::attrlist {
                bitmapcount: libc::ATTR_BIT_MAP_COUNT,
                reserved: 0,
                commonattr: ATTR_CMN_ADDEDTIME,
                volattr: 0,
                dirattr: 0,
                fileattr: 0,
                forkattr: 0,
            };
            let mut out = AddedTimeBuf {
                length: 0,
                tv_sec: 0,
                tv_nsec: 0,
            };
            let rc = unsafe {
                libc::getattrlist(
                    c_path.as_ptr(),
                    &mut al as *mut _ as *mut libc::c_void,
                    &mut out as *mut _ as *mut libc::c_void,
                    std::mem::size_of::<AddedTimeBuf>(),
                    libc::FSOPT_NOFOLLOW,
                )
            };
            if rc == 0 && out.tv_sec > 0 {
                let added = out.tv_sec;
                best = Some(best.map_or(added, |prev| prev.max(added)));
            }
        }

        best
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (path, is_app_bundle);
        None
    }
}

pub struct MetadataSummary {
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub dev: u64,
    pub ino: u64,
    pub nlink: u64,
    pub mtime: i64,
    pub dataless: bool,
}

pub fn summarize_metadata(md: &Metadata) -> MetadataSummary {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let dataless = is_dataless_metadata(md);
        let allocated_bytes = if dataless { 0 } else { md.blocks().saturating_mul(512) };
        MetadataSummary {
            allocated_bytes,
            logical_bytes: md.len(),
            dev: md.dev(),
            ino: md.ino(),
            nlink: md.nlink(),
            mtime: md.mtime(),
            dataless,
        }
    }
    #[cfg(not(unix))]
    {
        let mtime = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        MetadataSummary {
            allocated_bytes: md.len(),
            logical_bytes: md.len(),
            dev: 0,
            ino: 0,
            nlink: 1,
            mtime,
            dataless: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BulkEntryKind {
    File,
    Directory,
    Symlink,
    MountPoint,
    Skipped,
}

#[derive(Clone, Debug)]
pub struct BulkDirEntry {
    pub name: String,
    pub kind: BulkEntryKind,
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub dev: u64,
    pub ino: u64,
    pub nlink: u32,
    pub mtime: i64,
    pub dataless: bool,
    pub apfs_clone_id: Option<u64>,
}

/// Fast macOS bulk directory reader via `getattrlistbulk` (retrieving physical allocation, clone ID,
/// dataless status, and mount boundary flags for dozens of entries per kernel call).
#[cfg(target_os = "macos")]
pub fn read_dir_bulk_macos(dir_path: &Path) -> std::io::Result<Vec<BulkDirEntry>> {
    read_dir_bulk_inner(dir_path, true).or_else(|e| {
        if e.raw_os_error() == Some(libc::EINVAL) {
            // Non-APFS filesystems (e.g. exFAT, SMB, HFS+) reject extended clone attributes:
            // retry cleanly from offset 0 without `FSOPT_ATTR_CMN_EXTENDED`.
            read_dir_bulk_inner(dir_path, false)
        } else {
            Err(e)
        }
    })
}

/// Zero-allocation borrowed record decoded from a `getattrlistbulk(2)` kernel buffer.
#[derive(Clone, Copy, Debug)]
pub struct BulkRecordSlice<'a> {
    pub name_bytes: &'a [u8],
    pub kind: BulkEntryKind,
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub dev: u64,
    pub ino: u64,
    pub nlink: u32,
    pub mtime: i64,
    pub dataless: bool,
    pub apfs_clone_id: Option<u64>,
}

/// Zero-allocation, `unsafe`-free single-record decoder for macOS `getattrlistbulk(2)` packed
/// attribute buffers (directly verified for panic-freedom and offset overflow safety by AWS Kani).
/// Returns `Err(())` when the buffer ends or a malformed header length is encountered, `Ok(None)`
/// when a valid record is skipped (`.` / `..` / errored entry), or `Ok(Some(record))`.
pub fn decode_next_getattrlistbulk_record<'a>(
    buf: &'a [u8],
    offset: &mut usize,
) -> Result<Option<BulkRecordSlice<'a>>, ()> {
    const DARWIN_ATTR_CMN_NAME: u32 = 0x0000_0001;
    const DARWIN_ATTR_CMN_DEVID: u32 = 0x0000_0002;
    const DARWIN_ATTR_CMN_OBJTYPE: u32 = 0x0000_0008;
    const DARWIN_ATTR_CMN_MODTIME: u32 = 0x0000_0400;
    const DARWIN_ATTR_CMN_FLAGS: u32 = 0x0004_0000;
    const DARWIN_ATTR_CMN_FILEID: u32 = 0x0200_0000;
    const DARWIN_ATTR_CMN_ERROR: u32 = 0x2000_0000;
    const DARWIN_ATTR_DIR_MOUNTSTATUS: u32 = 0x0000_0004;
    const DARWIN_DIR_MNTSTATUS_MNTPOINT: u32 = 0x0000_0001;
    const DARWIN_ATTR_FILE_LINKCOUNT: u32 = 0x0000_0001;
    const DARWIN_ATTR_FILE_ALLOCSIZE: u32 = 0x0000_0004;
    const DARWIN_ATTR_FILE_DATALENGTH: u32 = 0x0000_0200;
    const DARWIN_ATTR_CMNEXT_CLONEID: u32 = 0x0000_0100;
    const DARWIN_ATTR_CMNEXT_EXT_FLAGS: u32 = 0x0000_0200;
    const DARWIN_EF_SHARES_ALL_BLOCKS: u64 = 0x0000_0040;
    const DARWIN_SF_DATALESS: u32 = 0x4000_0000;
    const VREG: u32 = 1;
    const VDIR: u32 = 2;
    const VLNK: u32 = 5;

    let read_u32 = |b: &[u8], o: usize| -> u32 {
        u32::from_ne_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
    };
    let read_u64 = |b: &[u8], o: usize| -> u64 {
        u64::from_ne_bytes([
            b[o],
            b[o + 1],
            b[o + 2],
            b[o + 3],
            b[o + 4],
            b[o + 5],
            b[o + 6],
            b[o + 7],
        ])
    };

    let cur = *offset;
    let min_hdr_end = cur.checked_add(24).ok_or(())?;
    if min_hdr_end > buf.len() {
        return Err(());
    }
    let rec_len = read_u32(buf, cur) as usize;
    if rec_len < 24 {
        return Err(());
    }
    let rec_end = cur.checked_add(rec_len).ok_or(())?;
    if rec_end > buf.len() {
        return Err(());
    }
    let rec = &buf[cur..rec_end];
    *offset = rec_end;

    let mut p = 4usize;
    let ret_cmn = read_u32(rec, p);
    let ret_dir = read_u32(rec, p + 8);
    let ret_file = read_u32(rec, p + 12);
    let ret_ext = read_u32(rec, p + 16);
    p += 20;

    let mut name_slice: &[u8] = &[];
    if ret_cmn & DARWIN_ATTR_CMN_NAME != 0 && p.saturating_add(8) <= rec.len() {
        let ref_pos = p;
        let str_disp = read_u32(rec, p) as i32;
        let str_len = read_u32(rec, p + 4) as usize;
        p += 8;
        let start_i64 = (ref_pos as i64).saturating_add(str_disp as i64);
        if start_i64 >= 0 {
            let start = start_i64 as usize;
            if start < rec.len() {
                let end = start.saturating_add(str_len).min(rec.len());
                let raw = &rec[start..end];
                let mut nul = 0usize;
                while nul < raw.len() && raw[nul] != 0 {
                    nul += 1;
                }
                name_slice = &raw[..nul];
            }
        }
    }

    let mut dev = 0u64;
    if ret_cmn & DARWIN_ATTR_CMN_DEVID != 0 && p.saturating_add(4) <= rec.len() {
        dev = (read_u32(rec, p) as i32) as u64;
        p += 4;
    }

    let mut obj_type = 0u32;
    if ret_cmn & DARWIN_ATTR_CMN_OBJTYPE != 0 && p.saturating_add(4) <= rec.len() {
        obj_type = read_u32(rec, p);
        p += 4;
    }

    let mut mtime = 0i64;
    if ret_cmn & DARWIN_ATTR_CMN_MODTIME != 0 && p.saturating_add(16) <= rec.len() {
        mtime = read_u64(rec, p) as i64;
        p += 16;
    }

    let mut bsd_flags = 0u32;
    if ret_cmn & DARWIN_ATTR_CMN_FLAGS != 0 && p.saturating_add(4) <= rec.len() {
        bsd_flags = read_u32(rec, p);
        p += 4;
    }

    let mut ino = 0u64;
    if ret_cmn & DARWIN_ATTR_CMN_FILEID != 0 && p.saturating_add(8) <= rec.len() {
        ino = read_u64(rec, p);
        p += 8;
    }

    if ret_cmn & DARWIN_ATTR_CMN_ERROR != 0 && p.saturating_add(4) <= rec.len() {
        let entry_err = read_u32(rec, p);
        if entry_err != 0 {
            return Ok(None);
        }
        p += 4;
    }

    let mut dir_mnt_status = 0u32;
    if ret_dir & DARWIN_ATTR_DIR_MOUNTSTATUS != 0 && p.saturating_add(4) <= rec.len() {
        dir_mnt_status = read_u32(rec, p);
        p += 4;
    }

    let mut nlink = 1u32;
    if ret_file & DARWIN_ATTR_FILE_LINKCOUNT != 0 && p.saturating_add(4) <= rec.len() {
        nlink = read_u32(rec, p);
        p += 4;
    }

    let mut alloc = 0u64;
    if ret_file & DARWIN_ATTR_FILE_ALLOCSIZE != 0 && p.saturating_add(8) <= rec.len() {
        alloc = read_u64(rec, p);
        p += 8;
    }

    let mut logical = 0u64;
    if ret_file & DARWIN_ATTR_FILE_DATALENGTH != 0 && p.saturating_add(8) <= rec.len() {
        logical = read_u64(rec, p);
        p += 8;
    }

    let mut clone_id = 0u64;
    if ret_ext & DARWIN_ATTR_CMNEXT_CLONEID != 0 && p.saturating_add(8) <= rec.len() {
        clone_id = read_u64(rec, p);
        p += 8;
    }

    let mut ext_flags = 0u64;
    if ret_ext & DARWIN_ATTR_CMNEXT_EXT_FLAGS != 0 && p.saturating_add(8) <= rec.len() {
        ext_flags = read_u64(rec, p);
    }

    let is_dot = name_slice.len() == 1 && name_slice[0] == b'.';
    let is_dotdot = name_slice.len() == 2 && name_slice[0] == b'.' && name_slice[1] == b'.';
    if name_slice.is_empty() || is_dot || is_dotdot {
        return Ok(None);
    }

    let dataless = bsd_flags & DARWIN_SF_DATALESS != 0;
    if dataless {
        alloc = 0;
    }

    let apfs_clone_id =
        (clone_id != 0 && (ext_flags & DARWIN_EF_SHARES_ALL_BLOCKS != 0)).then_some(clone_id);

    let kind = match obj_type {
        VDIR if dataless => BulkEntryKind::Skipped,
        VDIR => {
            if ret_dir & DARWIN_ATTR_DIR_MOUNTSTATUS != 0
                && (dir_mnt_status & DARWIN_DIR_MNTSTATUS_MNTPOINT != 0)
            {
                BulkEntryKind::MountPoint
            } else {
                BulkEntryKind::Directory
            }
        }
        VREG => BulkEntryKind::File,
        VLNK => BulkEntryKind::Symlink,
        _ => BulkEntryKind::Skipped,
    };

    Ok(Some(BulkRecordSlice {
        name_bytes: name_slice,
        kind,
        allocated_bytes: alloc,
        logical_bytes: logical,
        dev,
        ino,
        nlink,
        mtime,
        dataless,
        apfs_clone_id,
    }))
}

/// Pure, `unsafe`-free, overflow-hardened parser for macOS `getattrlistbulk(2)` packed attribute
/// buffers. Compiled unconditionally across platforms so both AWS Kani symbolic model checking
/// (on Linux CI) and `proptest` fuzzing verify the exact production byte-offset parser for
/// panic-freedom and memory safety across arbitrary malformed byte buffers.
pub fn parse_getattrlistbulk_buffer(buf: &[u8], count: usize, entries: &mut Vec<BulkDirEntry>) {
    let mut offset = 0usize;
    for _ in 0..count {
        match decode_next_getattrlistbulk_record(buf, &mut offset) {
            Ok(Some(rec)) => {
                entries.push(BulkDirEntry {
                    name: String::from_utf8_lossy(rec.name_bytes).into_owned(),
                    kind: rec.kind,
                    allocated_bytes: rec.allocated_bytes,
                    logical_bytes: rec.logical_bytes,
                    dev: rec.dev,
                    ino: rec.ino,
                    nlink: rec.nlink,
                    mtime: rec.mtime,
                    dataless: rec.dataless,
                    apfs_clone_id: rec.apfs_clone_id,
                });
            }
            Ok(None) => continue,
            Err(()) => break,
        }
    }
}

#[cfg(target_os = "macos")]
fn read_dir_bulk_inner(dir_path: &Path, request_clone_attrs: bool) -> std::io::Result<Vec<BulkDirEntry>> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    const ATTR_CMN_ERROR: u32 = 0x2000_0000;
    const FSOPT_ATTR_CMN_EXTENDED: u64 = 0x0000_0020;
    const ATTR_CMNEXT_CLONEID: u32 = 0x0000_0100;
    const ATTR_CMNEXT_EXT_FLAGS: u32 = 0x0000_0200;

    let c_path = CString::new(dir_path.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let fd = unsafe { libc::open(c_path.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    struct OwnedFd(i32);
    impl Drop for OwnedFd {
        fn drop(&mut self) {
            unsafe {
                libc::close(self.0);
            }
        }
    }
    let _fd_guard = OwnedFd(fd);

    let mut attrlist = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS
            | libc::ATTR_CMN_NAME
            | libc::ATTR_CMN_DEVID
            | libc::ATTR_CMN_OBJTYPE
            | libc::ATTR_CMN_MODTIME
            | libc::ATTR_CMN_FLAGS
            | libc::ATTR_CMN_FILEID
            | ATTR_CMN_ERROR,
        volattr: 0,
        dirattr: libc::ATTR_DIR_MOUNTSTATUS,
        fileattr: libc::ATTR_FILE_LINKCOUNT | libc::ATTR_FILE_ALLOCSIZE | libc::ATTR_FILE_DATALENGTH,
        forkattr: if request_clone_attrs {
            ATTR_CMNEXT_CLONEID | ATTR_CMNEXT_EXT_FLAGS
        } else {
            0
        },
    };
    let options: u64 = if request_clone_attrs { FSOPT_ATTR_CMN_EXTENDED } else { 0 };

    let mut buf = vec![0u8; 128 * 1024];
    let mut entries = Vec::new();

    loop {
        let count = unsafe {
            libc::getattrlistbulk(
                fd,
                &mut attrlist as *mut _ as *mut libc::c_void,
                buf.as_mut_ptr() as *mut libc::c_void,
                buf.len(),
                options,
            )
        };
        if count < 0 {
            return Err(std::io::Error::last_os_error());
        }
        if count == 0 {
            break;
        }
        parse_getattrlistbulk_buffer(&buf, count as usize, &mut entries);
    }

    Ok(entries)
}
