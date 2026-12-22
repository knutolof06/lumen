//! Widget süreci ile çalışan Lumen arasındaki bağ: tek soru, tek yanıt.
//!
//! Widget paket kimliğiyle ayrı bir süreçte çalışmak zorundadır; ekranlara kendisi dokunmaz,
//! ne istediğini yerel bir adlandırılmış kanaldan (named pipe) Lumen'e söyler.

use std::ffi::c_void;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{ERROR_PIPE_CONNECTED, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows::Win32::System::Pipes::{
    CallNamedPipeW, ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_MESSAGE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, PIPE_WAIT, PeekNamedPipe,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::core::HSTRING;

use crate::engine::{Core, Screen};

/// Kanal adı oturuma özeldir: hızlı kullanıcı değiştirmede herkes kendi Lumen'iyle konuşur.
fn pipe_name() -> HSTRING {
    let mut session = 0u32;
    unsafe {
        let _ = ProcessIdToSessionId(GetCurrentProcessId(), &mut session);
    }
    HSTRING::from(format!(r"\\.\pipe\Lumen.Brightness.{session}"))
}

const MAX: usize = 32 * 1024;

#[derive(Serialize, Deserialize)]
pub enum Ask {
    State,
    SetLevel(f32),
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub level: f32,
    pub screens: Vec<Screen>,
}

/// Lumen'e sorar; Lumen çalışmıyorsa `None`.
pub fn ask(what: &Ask) -> Option<State> {
    let msg = serde_json::to_vec(what).ok()?;
    let mut buf = vec![0u8; MAX];
    let mut got = 0u32;
    let ok = unsafe {
        CallNamedPipeW(
            &pipe_name(),
            Some(msg.as_ptr() as *const c_void),
            msg.len() as u32,
            Some(buf.as_mut_ptr() as *mut c_void),
            MAX as u32,
            &mut got,
            1000, // meşgulse bekleme süresi
        )
    };
    ok.as_bool().then(|| serde_json::from_slice(&buf[..got as usize]).ok())?
}

/// Lumen tarafı: soruları kendi iş parçacığında yanıtlar.
pub fn serve(core: Arc<Core>) {
    let _ = std::thread::Builder::new().name("lumen-link".into()).spawn(move || unsafe {
        let name = pipe_name();
        let pipe = loop {
            let h = CreateNamedPipeW(
                &name,
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                MAX as u32,
                1024,
                0,
                None,
            );
            if !h.is_invalid() {
                break h;
            }
            std::thread::sleep(Duration::from_secs(5)); // adı eski bir Lumen hâlâ tutuyor olabilir
        };
        let mut buf = [0u8; 1024];
        loop {
            if let Err(e) = ConnectNamedPipe(pipe, None)
                && e.code() != ERROR_PIPE_CONNECTED.to_hresult()
            {
                // İstemci sorusunu sormadan kapandı.
                let _ = DisconnectNamedPipe(pipe);
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            let mut got = 0u32;
            if has_question(pipe)
                && ReadFile(pipe, Some(&mut buf), Some(&mut got), None).is_ok()
                && let Ok(what) = serde_json::from_slice::<Ask>(&buf[..got as usize])
            {
                if let Ask::SetLevel(v) = what
                    && v.is_finite()
                {
                    core.nudge(v - core.level());
                }
                let state = State { level: core.level(), screens: core.screens() };
                if let Ok(reply) = serde_json::to_vec(&state) {
                    let _ = WriteFile(pipe, Some(&reply), None, None);
                    let _ = FlushFileBuffers(pipe);
                }
            }
            let _ = DisconnectNamedPipe(pipe);
        }
    });
}

/// Bağlanan istemcinin sorusunu kısa süre bekler: hiç yazmayan biri kanalı tutamasın.
fn has_question(pipe: HANDLE) -> bool {
    (0..50).any(|_| {
        let mut waiting = 0u32;
        let ok = unsafe { PeekNamedPipe(pipe, None, 0, None, Some(&mut waiting), None) }.is_ok();
        if ok && waiting == 0 {
            std::thread::sleep(Duration::from_millis(10));
        }
        waiting > 0
    })
}
