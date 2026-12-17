//! Render the production panel and native menu with fixtures. Never dispatch menu commands.
use super::*;
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;

/// Offscreen documentation preview. Only the fixture rows reach the bitmap.
#[test]
#[ignore = "writes the sample panel to target/panel.bmp"]
fn panel_bitmap() {
    use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, GdiFlush, SelectObject};

    let devices = menu::tests::devices();
    let dpi = 192;
    let (width, height) = panel::size(devices.len(), dpi);
    let size = (width * height * 4) as u32;
    let mut bmp = Vec::with_capacity((54 + size) as usize);
    bmp.extend_from_slice(b"BM");
    for value in [54 + size, 0, 54, 40, width as u32, (-height) as u32, 1 | (32 << 16), 0, size, 0, 0, 0, 0] {
        bmp.extend_from_slice(&value.to_le_bytes());
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let dc = CreateCompatibleDC(None);
        let previous = SelectObject(dc, bitmap.into());
        panel::paint(dc, width, height, dpi, &theme::current(), &devices);
        assert!(GdiFlush().as_bool());
        bmp.extend_from_slice(std::slice::from_raw_parts(bits.cast::<u8>(), size as usize));
        SelectObject(dc, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
    }
    std::fs::create_dir_all("target").unwrap();
    std::fs::write("target/panel.bmp", bmp).unwrap();
}

thread_local! {
    static LAYOUT: RefCell<Option<(HMENU, Vec<RECT>)>> = const { RefCell::new(None) };
}

// Popup menus are separate from the window captured by the preview tool.
// Measure the native rows while the menu is still displayed.
unsafe fn measure_menu() {
    LAYOUT.with(|state| {
        let mut state = state.borrow_mut();
        if let Some((menu, rows)) = state.as_mut() {
            let count = GetMenuItemCount(Some(*menu));
            let mut rects = Vec::new();
            for index in 0..count {
                let mut rect = RECT::default();
                if GetMenuItemRect(None, *menu, index as u32, &mut rect).is_err() {
                    return;
                }
                rects.push(rect);
            }
            if !rects.is_empty() {
                *rows = rects;
            }
        }
    });
}

unsafe extern "system" fn preview_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT | WM_ERASEBKGND => panel_proc(hwnd, msg, wp, lp),
        WM_ENTERIDLE if wp.0 == MSGF_MENU as usize => {
            measure_menu();
            LRESULT(0)
        }
        WM_TIMER => {
            measure_menu();
            let _ = EndMenu();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[test]
#[ignore = "interactive preview with no device access"]
fn panel_and_menu() {
    if std::env::var("PP_VISTA").as_deref() != Ok("mostrar") {
        return;
    }
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
        let class = w!("PremiumPerifericos.Vista");
        let title = w!("Premium Periféricos · Vista de prueba");
        let style = WS_CAPTION | WS_SYSMENU;
        let ex = WS_EX_APPWINDOW | WS_EX_TOPMOST;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(preview_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap(),
            lpszClassName: class,
            ..Default::default()
        };
        assert_ne!(RegisterClassExW(&wc), 0);
        let hwnd = CreateWindowExW(ex, class, title, style, 50, 80, 10, 10, None, None, Some(instance), None).unwrap();
        let dpi = GetDpiForWindow(hwnd);
        let devices = menu::tests::devices();
        let (width, height) = panel::size(devices.len(), dpi);
        let mut rc = RECT { right: width, bottom: height, ..Default::default() };
        AdjustWindowRectExForDpi(&mut rc, style, false, ex, dpi).unwrap();
        let shared = Shared::new();
        *shared.devices.lock().unwrap() = devices.clone();
        APP.with(|app| {
            *app.borrow_mut() = Some(App {
                hwnd,
                panel: hwnd,
                shared,
                theme: theme::current(),
                icon: None,
                panel_dpi: dpi,
                panel_size: (width, height),
                hidden_at: Instant::now(),
                taskbar_created: 0,
                worker: None,
            })
        });
        apply_theme();
        let (menu, _) = menu::build(&devices, true).unwrap();
        eprintln!("Preview {width}x{height}, {dpi} DPI");
        SetWindowPos(hwnd, Some(HWND_TOPMOST), 50, 80, rc.right - rc.left, rc.bottom - rc.top, SWP_SHOWWINDOW).unwrap();
        let _ = SetForegroundWindow(hwnd);
        LAYOUT.with(|state| state.replace(Some((menu, Vec::new()))));
        assert_ne!(SetTimer(Some(hwnd), 1, 9000, None), 0);
        let _ = TrackPopupMenuEx(menu, TPM_RETURNCMD.0, 90 + rc.right - rc.left, 80, hwnd, None);
        let _ = KillTimer(Some(hwnd), 1);
        let _ = DestroyMenu(menu);
        let _ = DestroyWindow(hwnd);
        APP.with(|app| app.borrow_mut().take());
        let _ = UnregisterClassW(class, Some(instance));
        let (_, rows) = LAYOUT.with(|state| state.take()).unwrap();
        eprintln!("Menu rows: {rows:?}");
        assert_eq!(rows.len(), 11);
        assert!(rows.iter().all(|r| r.right > r.left && r.bottom > r.top));
        assert!(rows.windows(2).all(|pair| pair[0].bottom <= pair[1].top));
    }
}
