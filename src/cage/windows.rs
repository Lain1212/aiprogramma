use super::label;
use anyhow::{Context, Result};
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, PipeReader},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    },
    path::Path,
    process::Command,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_NOT_SUPPORTED, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0},
    Security::*,
    Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW},
    System::{JobObjects::*, Threading::*},
};

fn last() -> anyhow::Error {
    io::Error::last_os_error().into()
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn rights(name: &[u16], what: OBJECT_SECURITY_INFORMATION) -> io::Result<Vec<u8>> {
    let mut size = 512;
    let mut now = Vec::new();
    for _ in 0..3 {
        now.resize(size as usize, 0u8);
        // SAFETY: строка завершена нулём, размер буфера передан, нужный размер пишется в свою переменную.
        if unsafe { GetFileSecurityW(name.as_ptr(), what, now.as_mut_ptr().cast(), size, &mut size) } != 0 {
            return Ok(now);
        }
        if size as usize <= now.len() {
            break;
        }
    }
    Err(io::Error::last_os_error())
}

fn set(name: &[u16], what: OBJECT_SECURITY_INFORMATION, rights: &[u8]) -> io::Result<()> {
    // SAFETY: строка завершена нулём, описание прав собрано целиком и живёт до конца вызова.
    if unsafe { SetFileSecurityW(name.as_ptr(), what, rights.as_ptr().cast_mut().cast()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Уровень файла или папки, если он отмечен.
#[cfg(test)]
pub fn level(path: &Path) -> io::Result<Option<u32>> {
    Ok(label::level(&rights(&wide(path.as_os_str()), LABEL_SECURITY_INFORMATION)?))
}

/// Ставит отметку клетки или снимает её. Чужие отметки не трогает. Говорит, изменилось ли что-нибудь.
pub fn mark(path: &Path, on: bool, user: &[u8]) -> io::Result<bool> {
    let name = wide(path.as_os_str());
    let old = rights(&name, LABEL_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION)?;
    if label::level(&old) != (!on).then_some(label::CAGE) {
        return Ok(false);
    }
    let new = label::mark(on.then_some(label::CAGE), &old);
    let done = set(&name, LABEL_SECURITY_INFORMATION, &new);
    if !done.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied) {
        return done.map(|()| true);
    }
    let (Some(more), Some(back)) = (label::lend(&old, user), label::restore(&old)) else {
        return done.map(|()| true);
    };
    set(&name, DACL_SECURITY_INFORMATION, &more)?;
    let done = set(&name, LABEL_SECURITY_INFORMATION, &new);
    set(&name, DACL_SECURITY_INFORMATION, &back)?;
    done.map(|()| true)
}

/// Прячет от клетки файл или папку приложения.
pub fn shut(path: &Path) -> io::Result<()> {
    let name = wide(path.as_os_str());
    let old = rights(&name, LABEL_SECURITY_INFORMATION)?;
    if label::level(&old).is_some() {
        return Ok(());
    }
    set(&name, LABEL_SECURITY_INFORMATION, &label::shut(&old))
}

fn known(kind: WELL_KNOWN_SID_TYPE) -> Result<Vec<u8>> {
    let mut sid = vec![0; SECURITY_MAX_SID_SIZE as usize];
    let mut size = SECURITY_MAX_SID_SIZE;
    // SAFETY: буфер вмещает любой SID, его размер передан.
    if unsafe { CreateWellKnownSid(kind, null_mut(), sid.as_mut_ptr().cast(), &mut size) } == 0 {
        return Err(last());
    }
    sid.truncate(size as usize);
    Ok(sid)
}

/// Первый SID из ответа Windows: пользователь или его сеанс.
fn whose(token: HANDLE, class: TOKEN_INFORMATION_CLASS, skip: usize) -> Result<Vec<u8>> {
    let mut size = 0;
    let mut answer = [0_u64; 64];
    // SAFETY: буфер выровнен, его размер передан.
    if unsafe {
        GetTokenInformation(token, class, answer.as_mut_ptr().cast(), size_of_val(&answer) as u32, &mut size)
    } == 0
    {
        return Err(last());
    }
    // SAFETY: ответ начинается со счётчика или сразу с записи, её указатель ведёт внутрь того же буфера.
    unsafe {
        let record = answer.as_ptr().cast::<u8>().add(skip).cast::<SID_AND_ATTRIBUTES>().read();
        let count = usize::from(*record.Sid.cast::<u8>().add(1));
        Ok(std::slice::from_raw_parts(record.Sid.cast::<u8>(), 8 + count * 4).to_vec())
    }
}

fn own(access: TOKEN_ACCESS_MASK) -> Result<OwnedHandle> {
    let mut raw = null_mut();
    // SAFETY: дескриптор текущего процесса всегда годен, результат получает одного владельца.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), access, &mut raw) == 0 {
            return Err(last());
        }
        Ok(OwnedHandle::from_raw_handle(raw))
    }
}

/// Диск, на котором клетка ничего не запрещает: файловая система без прав доступа или чужой компьютер.
pub fn unguarded() -> Option<String> {
    const REMOTE: u32 = 4;
    const DISC: u32 = 5;
    const RIGHTS: u32 = 8;
    // SAFETY: функция без параметров.
    let mask = unsafe { GetLogicalDrives() };
    let drives = (0..26).filter(|i| mask & (1 << i) != 0).map(|i| char::from(b'A' + i));
    drives.map(|letter| format!("{letter}:\\")).find(|root| {
        let name = wide(root.as_ref());
        let mut flags = 0;
        // SAFETY: строка завершена нулём, ненужные ответы не запрашиваются.
        unsafe {
            let kind = GetDriveTypeW(name.as_ptr());
            let (none, zero) = (null_mut(), null_mut());
            kind == REMOTE
                || kind != DISC
                    && GetVolumeInformationW(name.as_ptr(), none, 0, zero, null_mut(), &mut flags, null_mut(), 0) != 0
                    && flags & RIGHTS == 0
        }
    })
}

pub fn user() -> Result<Vec<u8>> {
    whose(own(TOKEN_QUERY)?.as_raw_handle(), TokenUser, 0)
}

pub struct Token(OwnedHandle);

/// Тот же пользователь, но без прав администратора и с уровнем доверия `level`.
pub fn token(level: u32) -> Result<Token> {
    let own = own(TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT)?;
    let user = whose(own.as_raw_handle(), TokenUser, 0)?;
    let logon = whose(own.as_raw_handle(), TokenLogonSid, 8).ok();
    let mut raw = null_mut();
    let flags = DISABLE_MAX_PRIVILEGE | LUA_TOKEN;
    // SAFETY: списков нет, результат получает одного владельца.
    let token = unsafe {
        if CreateRestrictedToken(own.as_raw_handle(), flags, 0, null(), 0, null(), 0, null(), &mut raw) == 0 {
            return Err(last()).context("Windows не дала урезать права");
        }
        OwnedHandle::from_raw_handle(raw)
    };
    const ALL: u32 = 0x1000_0000;
    const LOOK: u32 = 0xA000_0000;
    const INTEGRITY: u32 = 0x20;
    let system = known(WinLocalSystemSid)?;
    let mut allowed = vec![(user.as_slice(), ALL), (system.as_slice(), ALL)];
    allowed.extend(logon.iter().map(|sid| (sid.as_slice(), LOOK)));
    let rights = label::plain(&allowed);
    let rights = TOKEN_DEFAULT_DACL { DefaultDacl: rights[20..].as_ptr().cast_mut().cast() };
    let sid = label::sid(level);
    let trust = SID_AND_ATTRIBUTES { Sid: sid.as_ptr().cast_mut().cast(), Attributes: INTEGRITY };
    let trust = TOKEN_MANDATORY_LABEL { Label: trust };
    // SAFETY: списки живут до конца вызова, размер и вид каждой структуры соответствуют друг другу.
    let done = unsafe {
        let raw = token.as_raw_handle();
        SetTokenInformation(raw, TokenDefaultDacl, (&raw const rights).cast(), size_of_val(&rights) as u32) != 0
            && SetTokenInformation(raw, TokenIntegrityLevel, (&raw const trust).cast(), size_of_val(&trust) as u32)
                != 0
    };
    if done { Ok(Token(token)) } else { Err(last()).context("Windows не дала урезать права") }
}

pub struct Process {
    process: OwnedHandle,
    job: OwnedHandle,
}

impl Process {
    pub fn start(cmd: &Command, extra: &[(OsString, OsString)], token: &Token) -> Result<(Self, [PipeReader; 2])> {
        // Запреты для экрана не ставятся, если приложение само запущено внутри чужого задания.
        Self::launch(cmd, extra, token, true).or_else(|e| match e.downcast_ref::<io::Error>() {
            Some(io) if io.raw_os_error() == Some(ERROR_NOT_SUPPORTED as i32) => Self::launch(cmd, extra, token, false),
            _ => Err(e),
        })
    }

    fn launch(
        cmd: &Command,
        extra: &[(OsString, OsString)],
        token: &Token,
        screen: bool,
    ) -> Result<(Self, [PipeReader; 2])> {
        let ((out, their_out), (err, their_err)) = (io::pipe()?, io::pipe()?);
        let nothing = File::open(r"\\.\NUL")?;
        let ends = [nothing.as_raw_handle(), their_out.as_raw_handle(), their_err.as_raw_handle()];
        let job = job(screen)?;
        let jobs = [job.as_raw_handle()];
        let mut line = Vec::new();
        crate::platform::quote(cmd.get_program(), &mut line);
        for arg in cmd.get_args() {
            line.push(b' '.into());
            crate::platform::quote(arg, &mut line);
        }
        line.push(0);
        let folder = cmd.get_current_dir().map(|dir| wide(dir.as_os_str())).context("Нет папки запуска")?;
        let variables = variables(cmd, extra);
        let mut created = PROCESS_INFORMATION::default();
        let mut size = 0;
        // SAFETY: первый вызов только узнаёт размер, список живёт в своём буфере до удаления, строки завершены нулём.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut size);
            let mut buffer = vec![0_usize; size.div_ceil(size_of::<usize>())];
            let list = buffer.as_mut_ptr().cast();
            if InitializeProcThreadAttributeList(list, 2, 0, &mut size) == 0 {
                return Err(last());
            }
            let set = |name: u32, handles: &[RawHandle]| {
                let (at, size) = (handles.as_ptr().cast(), size_of_val(handles));
                UpdateProcThreadAttribute(list, 0, name as usize, at, size, null_mut(), null()) != 0
            };
            let mut start = STARTUPINFOEXW::default();
            start.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            [start.StartupInfo.hStdInput, start.StartupInfo.hStdOutput, start.StartupInfo.hStdError] = ends;
            start.lpAttributeList = list;
            let started = set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &ends)
                && set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)
                && ends.iter().all(|end| SetHandleInformation(*end, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) != 0)
                && CreateProcessAsUserW(
                    token.0.as_raw_handle(),
                    null(),
                    line.as_mut_ptr(),
                    null(),
                    null(),
                    1,
                    EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                    variables.as_ptr().cast(),
                    folder.as_ptr(),
                    (&raw const start).cast(),
                    &mut created,
                ) != 0;
            let error = last();
            DeleteProcThreadAttributeList(list);
            if !started {
                return Err(error).context("Windows не запустила команду с урезанными правами");
            }
            drop(OwnedHandle::from_raw_handle(created.hThread));
            Ok((Self { process: OwnedHandle::from_raw_handle(created.hProcess), job }, [out, err]))
        }
    }

    pub fn ended(&self) -> Result<Option<i32>> {
        let mut code = 0;
        // SAFETY: дескриптор процесса принадлежит этой структуре.
        unsafe {
            if WaitForSingleObject(self.process.as_raw_handle(), 0) != WAIT_OBJECT_0 {
                return Ok(None);
            }
            if GetExitCodeProcess(self.process.as_raw_handle(), &mut code) == 0 {
                return Err(last());
            }
        }
        Ok(Some(code as i32))
    }

    pub fn kill(&self) {
        // SAFETY: дескриптор задания принадлежит этой структуре.
        unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) };
    }
}

fn variables(cmd: &Command, extra: &[(OsString, OsString)]) -> Vec<u16> {
    let mut all: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let own = cmd.get_envs().filter_map(|(name, value)| Some((name.to_owned(), value?.to_owned())));
    for (name, value) in own.chain(extra.iter().cloned()) {
        all.retain(|(known, _)| !known.eq_ignore_ascii_case(&name));
        all.push((name, value));
    }
    all.sort_by_key(|(name, _)| name.to_ascii_uppercase());
    let mut block = Vec::new();
    for (name, value) in all {
        block.extend(name.encode_wide().chain([b'='.into()]).chain(value.encode_wide()).chain([0]));
    }
    block.push(0);
    block
}

fn job(screen: bool) -> Result<OwnedHandle> {
    // SAFETY: безымянный объект задания, владелец один.
    let job = unsafe {
        let raw = CreateJobObjectW(null(), null());
        if raw.is_null() {
            return Err(last());
        }
        OwnedHandle::from_raw_handle(raw)
    };
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let limits = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
            | JOB_OBJECT_UILIMIT_EXITWINDOWS
            | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
            | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS,
    };
    // SAFETY: размер и вид каждой структуры соответствуют друг другу.
    let limited = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        ) != 0
            && (!screen
                || SetInformationJobObject(
                    job.as_raw_handle(),
                    JobObjectBasicUIRestrictions,
                    (&raw const limits).cast(),
                    size_of_val(&limits) as u32,
                ) != 0)
    };
    if limited { Ok(job) } else { Err(last()) }
}
