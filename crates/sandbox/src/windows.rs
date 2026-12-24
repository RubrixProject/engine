//! AppContainer and job object.
//!
//! An AppContainer is an identity of its own. It may open only what is explicitly open to it, which
//! excludes the files of the user, and without capabilities it has no network. The job object adds
//! what an AppContainer allows: limits for memory and processes, and no clipboard.

use crate::{Memory, Options, Protection};
use std::{
    fs::{File, OpenOptions},
    io::{self, Error, ErrorKind},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
    sync::{
        Once,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Security::{Authorization::*, Isolation::*, *},
        Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ},
        System::{JobObjects::*, Memory::*, Pipes::CreatePipe, ProcessStatus::*, Threading::*},
    },
    core::BOOL,
};

fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}
/// For functions that return zero when they fail.
fn done(result: BOOL) -> io::Result<()> {
    if result == 0 { Err(Error::last_os_error()) } else { Ok(()) }
}
/// For functions that return the error itself.
fn code(result: u32) -> io::Result<()> {
    if result == 0 { Ok(()) } else { Err(Error::from_raw_os_error(result as i32)) }
}

// ---- Identities ----

/// Our own copy of a security identifier. Whole u64, because it has to be aligned.
#[derive(Clone, Debug)]
struct Sid(Vec<u64>);

impl Sid {
    fn as_ptr(&self) -> PSID {
        self.0.as_ptr().cast_mut().cast()
    }
    /// All AppContainers together.
    fn all_containers() -> io::Result<Sid> {
        let mut sid = Sid(vec![0; SECURITY_MAX_SID_SIZE as usize / 8 + 1]);
        let mut bytes = SECURITY_MAX_SID_SIZE;
        // SAFETY: the buffer has room for `bytes` bytes and is writable.
        done(unsafe {
            CreateWellKnownSid(WinBuiltinAnyPackageSid, null_mut(), sid.0.as_mut_ptr().cast(), &mut bytes)
        })?;
        Ok(sid)
    }
    /// Copies one that Windows allocated, and frees that.
    ///
    /// # Safety
    /// `from` must be a valid identifier from `userenv.dll` that nobody else frees.
    unsafe fn take(from: PSID) -> io::Result<Sid> {
        // SAFETY: `from` is valid, the buffer is as long as Windows says, and `from` is not used afterwards.
        unsafe {
            let bytes = GetLengthSid(from);
            let mut sid = Sid(vec![0; bytes as usize / 8 + 1]);
            let copied = done(CopySid(bytes, sid.0.as_mut_ptr().cast(), from));
            FreeSid(from);
            copied.map(|()| sid)
        }
    }
}

/// The identity of one game on this computer. The system keeps a folder for it.
///
/// Every game has its own, so one game cannot see what another one stored.
#[derive(Debug)]
pub struct Profile {
    name: String,
    sid: Sid,
    temporary: bool,
}

const TEMPORARY: &str = "temporary-game-";

impl Profile {
    /// The permanent profile with this name, up to 64 letters, digits, dots and dashes.
    pub fn open(name: &str) -> io::Result<Profile> {
        let good = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '.';
        if name.is_empty() || name.len() > 64 || !name.chars().all(good) {
            return Err(Error::new(ErrorKind::InvalidInput, format!("\"{name}\" cannot be the name of a profile")));
        }
        let (text, mut sid) = (wide(name), null_mut());
        // Two players of a new game begin at the same moment. For the second, a profile that is half ready looks like
        // one that is there, and then its program does not start.
        let _turn = Turn::take(&format!("Local\\rubrix-profile-{name}"))?;
        // SAFETY: the strings end with zero, there are no capabilities, and `sid` can be written.
        let mut result =
            unsafe { CreateAppContainerProfile(text.as_ptr(), text.as_ptr(), text.as_ptr(), null(), 0, &mut sid) };
        if result == hresult(ERROR_ALREADY_EXISTS) {
            // SAFETY: as above.
            result = unsafe { DeriveAppContainerSidFromAppContainerName(text.as_ptr(), &mut sid) };
        }
        if result < 0 || sid.is_null() {
            return Err(Error::other(format!("Windows cannot create the profile {name}: {result:#x}")));
        }
        // SAFETY: one of the two functions returned it, and it is freed only there.
        Ok(Profile { name: name.into(), sid: unsafe { Sid::take(sid) }?, temporary: false })
    }

    /// A new profile that disappears when this is dropped, for tests and for trying things out.
    pub fn temporary() -> io::Result<Profile> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        static CLEAN: Once = Once::new();
        CLEAN.call_once(remove_forgotten);
        let name = format!("{TEMPORARY}{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let mut profile = Profile::open(&name)?;
        profile.temporary = true;
        Ok(profile)
    }

    /// Removes the profile and everything that was stored in it. For uninstalling a game.
    pub fn remove(self) -> io::Result<()> {
        delete(&self.name)
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        if self.temporary {
            let _ = delete(&self.name);
        }
    }
}

/// Only one thread of all programs has the turn with this name. Ends when it is dropped, or with the program. Windows
/// wants the same thread to give it back, so it cannot go to another one.
struct Turn(OwnedHandle, std::marker::PhantomData<*const ()>);

impl Turn {
    fn take(name: &str) -> io::Result<Turn> {
        // SAFETY: the name ends with zero. A handle that is not null is ours. Whoever had the turn before may have ended
        // without giving it back, and then it is ours all the same.
        unsafe {
            let handle = CreateMutexW(null(), 0, wide(name).as_ptr());
            done(BOOL::from(!handle.is_null()))?;
            let turn = Turn(own(handle), std::marker::PhantomData);
            match WaitForSingleObject(handle, 20_000) {
                WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(turn),
                WAIT_TIMEOUT => Err(ErrorKind::TimedOut.into()),
                _ => Err(Error::last_os_error()),
            }
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        // SAFETY: the handle is valid until the end of this function.
        unsafe { ReleaseMutex(self.0.as_raw_handle().cast()) };
    }
}

const fn hresult(error: u32) -> i32 {
    (0x8007_0000 | error) as i32
}

fn delete(name: &str) -> io::Result<()> {
    // SAFETY: the string ends with zero. Without such a profile, nothing happens.
    let result = unsafe { DeleteAppContainerProfile(wide(name).as_ptr()) };
    if result < 0 {
        Err(Error::other(format!("Windows cannot remove the profile {name}: {result:#x}")))
    } else {
        Ok(())
    }
}

/// A program that was ended from outside could not remove its temporary profiles. We do it later.
fn remove_forgotten() {
    let Some(home) = std::env::var_os("LOCALAPPDATA") else { return };
    for entry in std::fs::read_dir(Path::new(&home).join("Packages")).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|n| n.starts_with(TEMPORARY)) else { continue };
        let owner = name[TEMPORARY.len()..].split('-').next().and_then(|n| n.parse::<u32>().ok());
        if owner.is_some_and(|id| id != std::process::id() && !exists(id)) {
            let _ = delete(name);
        }
    }
}

fn exists(process: u32) -> bool {
    // SAFETY: only asks for a handle, which is closed at once.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
        let mut code = 0;
        let runs = !handle.is_null() && GetExitCodeProcess(handle, &mut code) != 0 && code == STILL_ACTIVE as u32;
        if !handle.is_null() {
            CloseHandle(handle);
        }
        runs
    }
}

/// Lets every AppContainer read and start what is in this folder, and nothing more.
pub fn open_for_restricted_programs(folder: &Path) -> io::Result<()> {
    let (name, everyone) = (wide(folder), Sid::all_containers()?);
    let rule = EXPLICIT_ACCESS_W {
        grfAccessPermissions: FILE_GENERIC_READ | FILE_GENERIC_EXECUTE,
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: SUB_CONTAINERS_AND_OBJECTS_INHERIT,
        Trustee: TRUSTEE_W {
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
            ptstrName: everyone.as_ptr().cast(),
            ..Default::default()
        },
    };
    let (mut old, mut new, mut descriptor) = (null_mut(), null_mut(), null_mut());
    // SAFETY: all pointers are valid for the calls. `old` points into `descriptor`, which is freed
    // last. Windows allocated `descriptor` and `new`, and LocalFree is the right way to free both.
    unsafe {
        code(GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut old,
            null_mut(),
            &mut descriptor,
        ))?;
        let result = code(SetEntriesInAclW(1, &rule, old, &mut new)).and_then(|()| {
            code(SetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                new,
                null(),
            ))
        });
        LocalFree(new.cast());
        LocalFree(descriptor);
        result
    }
}

// ---- Processes ----

pub struct Child {
    process: OwnedHandle,
    job: OwnedHandle,
    id: u32,
}

/// # Safety
/// `handle` must be valid and belong to nobody else.
unsafe fn own(handle: HANDLE) -> OwnedHandle {
    // SAFETY: promised by the caller.
    unsafe { OwnedHandle::from_raw_handle(handle.cast()) }
}

/// A job that ends with its last handle, so also when our own program crashes.
fn job(options: &Options<'_>) -> io::Result<OwnedHandle> {
    let protect = matches!(options.protection, Protection::Full(_));
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_PROCESS_MEMORY
        | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    limits.ProcessMemoryLimit = usize::try_from(options.memory).unwrap_or(usize::MAX);
    if protect {
        limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
    }
    let screen = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: JOB_OBJECT_UILIMIT_READCLIPBOARD
            | JOB_OBJECT_UILIMIT_WRITECLIPBOARD
            | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
            | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
            | JOB_OBJECT_UILIMIT_GLOBALATOMS
            | JOB_OBJECT_UILIMIT_DESKTOP
            | JOB_OBJECT_UILIMIT_EXITWINDOWS,
    };
    // SAFETY: the job was just created, and both structures have the type and size we name.
    unsafe {
        let handle = CreateJobObjectW(null(), null());
        done(BOOL::from(!handle.is_null()))?;
        let job = own(handle);
        done(SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ))?;
        if protect {
            done(SetInformationJobObject(
                handle,
                JobObjectBasicUIRestrictions,
                (&raw const screen).cast(),
                size_of_val(&screen) as u32,
            ))?;
        }
        Ok(job)
    }
}

/// Room in a pipe. A usual message fits, so that sending one does not wait for the other side.
const PIPE: u32 = 256 << 10;

/// Reading end and writing end. Nobody inherits them yet.
fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write) = (null_mut(), null_mut());
    // SAFETY: both can be written, and both are ours afterwards.
    unsafe {
        done(CreatePipe(&mut read, &mut write, null(), PIPE))?;
        Ok((own(read), own(write)))
    }
}

/// What a new process is allowed and gets. Owns everything the list of Windows only points to.
struct Attributes {
    list: Vec<usize>,
    _handles: Vec<HANDLE>,
    _capabilities: Box<SECURITY_CAPABILITIES>,
    _no_children: Box<u32>,
}

impl Attributes {
    fn new(mut handles: Vec<HANDLE>, job: HANDLE, protection: Protection<'_>) -> io::Result<Attributes> {
        let mut bytes = 0;
        // SAFETY: with no list, this only tells the size.
        unsafe { InitializeProcThreadAttributeList(null_mut(), 4, 0, &mut bytes) };
        let mut list = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        // SAFETY: the list has the size Windows asked for.
        done(unsafe { InitializeProcThreadAttributeList(list.as_mut_ptr().cast(), 4, 0, &mut bytes) })?;
        let sid = if let Protection::Full(profile) = protection { profile.sid.as_ptr() } else { null_mut() };
        let inherited = handles.len();
        handles.push(job);
        let mut a = Attributes {
            list,
            _handles: handles,
            _capabilities: Box::new(SECURITY_CAPABILITIES { AppContainerSid: sid, ..Default::default() }),
            _no_children: Box::new(1), // PROCESS_CREATION_CHILD_PROCESS_RESTRICTED
        };
        let list = a.list.as_mut_ptr().cast();
        // SAFETY: the list is ready. Everything it will point to is on the heap and lives as long
        // as `a`, and the profile lives longer than the call that uses it.
        unsafe {
            let set = |attribute: u32, value: *const core::ffi::c_void, size: usize| {
                done(UpdateProcThreadAttribute(list, 0, attribute as usize, value, size, null_mut(), null()))
            };
            let handle = size_of::<HANDLE>();
            set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, a._handles.as_ptr().cast(), inherited * handle)?;
            set(PROC_THREAD_ATTRIBUTE_JOB_LIST, a._handles[inherited..].as_ptr().cast(), handle)?;
            if !sid.is_null() {
                let capabilities = (&raw const *a._capabilities).cast();
                set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, capabilities, size_of::<SECURITY_CAPABILITIES>())?;
                set(PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, (&raw const *a._no_children).cast(), size_of::<u32>())?;
            }
        }
        Ok(a)
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: `new` prepared the list before it made this value.
        unsafe { DeleteProcThreadAttributeList(self.list.as_mut_ptr().cast()) };
    }
}

pub fn start(program: &Path, options: &Options<'_>) -> io::Result<(Child, File, File)> {
    let job = job(options)?;
    let (their_input, our_input) = pipe()?;
    let (our_output, their_output) = pipe()?;
    let nowhere = OwnedHandle::from(OpenOptions::new().write(true).open(r"\\.\NUL")?);
    let theirs = [&their_input, &their_output, &nowhere].map(|h| h.as_raw_handle().cast());
    let attributes = Attributes::new(theirs.to_vec(), job.as_raw_handle().cast(), options.protection)?;

    let mut info = STARTUPINFOEXW::default();
    info.StartupInfo.cb = size_of_val(&info) as u32;
    info.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    [info.StartupInfo.hStdInput, info.StartupInfo.hStdOutput, info.StartupInfo.hStdError] = theirs;
    info.lpAttributeList = attributes.list.as_ptr().cast_mut().cast();

    let file = wide(program);
    let mut line = command_line(program, options.arguments)?;
    let environment = environment();
    let folder = wide(program.parent().unwrap_or(program));
    let mut process = PROCESS_INFORMATION::default();
    // Without any console: a hidden one would need a second process, which is forbidden.
    // SAFETY: every pointer is valid for the call, texts end with zero, and `line` can be written.
    // The three handles may be inherited only from here on. Another thread that starts a program at
    // this moment could inherit them too. That program would keep a pipe open, which is why nobody
    // relies on a closed pipe alone: a supervisor also has deadlines and watches the process.
    let started = unsafe {
        for handle in theirs {
            done(SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT))?;
        }
        done(CreateProcessW(
            file.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT | DETACHED_PROCESS | CREATE_UNICODE_ENVIRONMENT,
            environment.as_ptr().cast(),
            folder.as_ptr(),
            &info.StartupInfo,
            &mut process,
        ))
    };
    started?;
    // SAFETY: Windows just gave us these two handles.
    let process_handle = unsafe {
        drop(own(process.hThread));
        own(process.hProcess)
    };
    Ok((Child { process: process_handle, job, id: process.dwProcessId }, our_input.into(), our_output.into()))
}

/// The program and its arguments, as programs written in Rust or C take them apart again.
fn command_line(program: &Path, arguments: &[&str]) -> io::Result<Vec<u16>> {
    let mut line = vec![u16::from(b'"')];
    line.extend(program.as_os_str().encode_wide());
    line.push(u16::from(b'"'));
    for argument in arguments {
        // Everything else would need the strange rules for quotes and backslashes.
        if argument.contains(['"', '\0']) || argument.ends_with('\\') {
            return Err(Error::new(ErrorKind::InvalidInput, format!("the argument {argument:?} is not supported")));
        }
        line.extend(format!(" \"{argument}\"").encode_utf16());
    }
    line.push(0);
    Ok(line)
}

/// Only what Windows itself needs. The usual environment tells much about the user.
///
/// Without `LOCALAPPDATA` no AppContainer starts. Windows replaces it with the folder of the profile.
fn environment() -> Vec<u16> {
    let mut block = Vec::new();
    for name in ["LOCALAPPDATA", "SystemDrive", "SystemRoot"] {
        if let Some(value) = std::env::var_os(name) {
            block.extend(format!("{name}=").encode_utf16());
            block.extend(wide(value));
        }
    }
    block.push(0);
    block
}

impl Child {
    fn handle(&self) -> HANDLE {
        self.process.as_raw_handle().cast()
    }
    pub fn id(&self) -> u32 {
        self.id
    }
    pub fn end(&self) {
        // SAFETY: the handle belongs to us. If the job is empty already, nothing happens.
        unsafe { TerminateJobObject(self.job.as_raw_handle().cast(), 1) };
    }
    pub fn wait(&self, limit: Duration) -> io::Result<Option<u32>> {
        let ms = u32::try_from(limit.as_millis()).unwrap_or(u32::MAX).min(u32::MAX - 1);
        let mut code = 0;
        // SAFETY: the handle belongs to us, and `code` can be written.
        unsafe {
            match WaitForSingleObject(self.handle(), ms) {
                WAIT_OBJECT_0 => done(GetExitCodeProcess(self.handle(), &mut code)).map(|()| Some(code)),
                WAIT_TIMEOUT => Ok(None),
                _ => Err(Error::last_os_error()),
            }
        }
    }
    pub fn memory(&self) -> io::Result<Memory> {
        memory_of(self.handle())
    }
}

fn memory_of(process: HANDLE) -> io::Result<Memory> {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of_val(&counters) as u32;
    // SAFETY: every caller holds the process open, and the structure is as large as we say.
    done(unsafe { K32GetProcessMemoryInfo(process, (&raw mut counters).cast(), size) })?;
    Ok(Memory { resident: counters.WorkingSetSize as u64, private: counters.PrivateUsage as u64 })
}

/// Asks Windows, so nobody can be wrong about it.
pub fn is_restricted() -> bool {
    let (mut token, mut restricted, mut bytes) = (null_mut(), 0u32, 0);
    // SAFETY: Windows gives us the token, and we close it. `restricted` has room for the four bytes we name.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) != 0 {
            let token = own(token);
            let into = (&raw mut restricted).cast();
            GetTokenInformation(token.as_raw_handle().cast(), TokenIsAppContainer, into, 4, &mut bytes);
        }
    }
    restricted != 0
}

/// Empties the caches of all heaps, also of those that belong to a driver.
pub fn return_unused_memory() {
    // The first version of this request, and no flags.
    let how = [1u32, 0];
    // On a busy computer, one of 60 calls did nothing, although Windows says that it did. The next one always worked.
    for _ in 0..2 {
        // SAFETY: no heap is named, which means all of them. `how` has the form and the size that Windows wants. Only
        // memory that nobody uses changes, and if Windows refuses, nothing does.
        unsafe {
            HeapSetInformation(null_mut(), HeapOptimizeResources, (&raw const how).cast(), size_of_val(&how));
        }
    }
}

pub fn own_memory() -> io::Result<Memory> {
    // SAFETY: a call without conditions. What it returns stands for this process and is never closed.
    memory_of(unsafe { GetCurrentProcess() })
}
