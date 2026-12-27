use std::ffi::c_void;

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumWindows(each: extern "system" fn(*mut c_void, isize) -> i32, data: isize) -> i32;
    fn IsWindowVisible(window: *mut c_void) -> i32;
    fn GetWindowTextW(window: *mut c_void, text: *mut u16, length: i32) -> i32;
    fn GetWindowThreadProcessId(window: *mut c_void, process: *mut u32) -> u32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(access: u32, inherit: i32, process: u32) -> *mut c_void;
    fn QueryFullProcessImageNameW(process: *mut c_void, flags: u32, name: *mut u16, length: *mut u32) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

fn is_code(window: *mut c_void) -> bool {
    let mut id = 0;
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    let found = unsafe {
        GetWindowThreadProcessId(window, &mut id);
        let process = OpenProcess(0x1000, 0, id);
        if process.is_null() {
            return false;
        }
        let found = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length);
        CloseHandle(process);
        found
    };
    found != 0
        && String::from_utf16_lossy(&path[..length as usize])
            .rsplit('\\')
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("Code.exe"))
}

extern "system" fn each(window: *mut c_void, data: isize) -> i32 {
    let mut text = [0u16; 1024];
    let length = unsafe {
        if IsWindowVisible(window) == 0 {
            return 1;
        }
        GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32)
    };
    if length <= 0 || !is_code(window) {
        return 1;
    }
    unsafe { *(data as *mut Option<String>) = Some(String::from_utf16_lossy(&text[..length as usize])) };
    0
}

pub fn title() -> Option<String> {
    let mut title = None;
    unsafe { EnumWindows(each, &raw mut title as isize) };
    title
}
