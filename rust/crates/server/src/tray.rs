//! Windows tray application: the server lives in the notification area and the
//! pairing QR code can be shown at any moment.
//!
//! The QR carries a one-time code, so the window keeps a code open while it is
//! visible and silently opens a new one when the previous code expires. Hiding
//! the window also closes the pairing window.

use crate::state::{PushProgress, ServerState};
use std::sync::Arc;

/// Starts the tray UI on its own thread.
///
/// The returned receiver resolves when the user picks "Выход" in the tray menu.
/// `None` means no tray is running (other platforms, or the thread failed to
/// start); the caller then keeps the server running headless.
#[cfg(not(windows))]
pub fn spawn(
    _state: Arc<ServerState>,
    _host: String,
    _fingerprint: String,
    _show: Option<crate::single_instance::ShowEvent>,
    _alerts: std::sync::mpsc::Receiver<std::path::PathBuf>,
) -> Option<tokio::sync::oneshot::Receiver<()>> {
    None
}

#[cfg(windows)]
pub fn spawn(
    state: Arc<ServerState>,
    host: String,
    fingerprint: String,
    show: Option<crate::single_instance::ShowEvent>,
    alerts: std::sync::mpsc::Receiver<std::path::PathBuf>,
) -> Option<tokio::sync::oneshot::Receiver<()>> {
    let (quit_tx, quit_rx) = tokio::sync::oneshot::channel();
    let started = std::thread::Builder::new()
        .name("pc-remote-tray".into())
        .spawn(move || {
            if let Err(err) = run(state, host, fingerprint, show, alerts, quit_tx) {
                tracing::error!(%err, "tray UI stopped; the server keeps running headless");
            }
        });
    match started {
        Ok(_) => Some(quit_rx),
        Err(err) => {
            tracing::error!(%err, "failed to start the tray UI");
            None
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::pairing;
    use native_windows_gui as nwg;
    use std::cell::{Cell, RefCell};
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use tokio::sync::oneshot::Sender;

    const WIDTH: i32 = 420;
    const QR_Y: i32 = 56;
    const QR_TARGET: u32 = 280;
    const TRAY_TIP: &str = "PC Remote — сопряжение телефона";
    /// Size of the "file received" window, pixels.
    const FILE_WIDTH: i32 = 360;
    const FILE_HEIGHT: i32 = 148;
    /// Size of the "file sending" window, pixels.
    const SEND_WIDTH: i32 = 360;
    const SEND_HEIGHT: i32 = 128;
    /// Ticks the finished send window stays up (the ticker runs every 500 ms).
    const SEND_DONE_TICKS: u32 = 8;
    /// Ticks without a progress report before the send window hides.
    const SEND_STALE_TICKS: u32 = 120;
    const TASKBAR_CREATED_HANDLER_ID: usize = 0x10001;
    /// Check the tray for about ten seconds after startup. At sign-in the
    /// shell may not accept NIM_ADD yet.
    const TRAY_REGISTER_RETRY_LIMIT: u8 = 20;

    pub(super) fn run(
        state: Arc<ServerState>,
        host: String,
        fingerprint: String,
        show: Option<crate::single_instance::ShowEvent>,
        alerts: std::sync::mpsc::Receiver<PathBuf>,
        quit: Sender<()>,
    ) -> anyhow::Result<()> {
        nwg::init().map_err(|err| anyhow::anyhow!("{err}"))?;
        let ui = Ui::build(state, host, fingerprint, show, alerts, quit)?;
        nwg::dispatch_thread_events();
        drop(ui);
        Ok(())
    }

    /// Builds the tray icon, the QR window and the event wiring.
    #[allow(dead_code)] // several controls are only kept alive by the struct
    struct Ui {
        window: nwg::Window,
        qr_frame: nwg::ImageFrame,
        title: nwg::Label,
        status: nwg::Label,
        address: nwg::Label,
        hint: nwg::Label,
        new_code_btn: nwg::Button,
        folder_btn: nwg::Button,
        hide_btn: nwg::Button,
        tray: RefCell<nwg::TrayNotification>,
        tray_retry: Cell<u8>,
        file_window: nwg::Window,
        file_name: nwg::Label,
        file_open_btn: nwg::Button,
        file_folder_btn: nwg::Button,
        file_close_btn: nwg::Button,
        file_notice: nwg::Notice,
        received: Arc<Mutex<Option<PathBuf>>>,
        current_file: RefCell<Option<PathBuf>>,
        file_handler: RefCell<Option<nwg::EventHandler>>,
        send_window: nwg::Window,
        send_name: nwg::Label,
        send_bar: nwg::ProgressBar,
        send_status: nwg::Label,
        send_handler: RefCell<Option<nwg::EventHandler>>,
        /// Latest push progress from the server; polled by the ticker.
        send_rx: RefCell<tokio::sync::watch::Receiver<Option<PushProgress>>>,
        /// Ticks left before the send window hides.
        send_hide_ticks: Cell<u32>,
        menu: nwg::Menu,
        item_show: nwg::MenuItem,
        item_folder: nwg::MenuItem,
        item_send: nwg::MenuItem,
        item_autostart: nwg::MenuItem,
        item_unpair: nwg::MenuItem,
        item_exit: nwg::MenuItem,
        ticker: nwg::AnimationTimer,
        notice: nwg::Notice,
        icon: nwg::Icon,
        title_font: nwg::Font,
        bitmap: RefCell<Option<nwg::Bitmap>>,
        handler: RefCell<Option<nwg::EventHandler>>,
        raw_handler: RefCell<Option<nwg::RawEventHandler>>,
        state: Arc<ServerState>,
        host: String,
        fingerprint: String,
        scale: u32,
        quit: RefCell<Option<Sender<()>>>,
    }

    impl Ui {
        fn build(
            state: Arc<ServerState>,
            host: String,
            fingerprint: String,
            show: Option<crate::single_instance::ShowEvent>,
            alerts: std::sync::mpsc::Receiver<PathBuf>,
            quit: Sender<()>,
        ) -> anyhow::Result<Rc<Self>> {
            let port = state.config.port;
            // The real code is always six digits, so a sample URI gives the
            // final QR geometry before any code exists.
            let sample = pairing::pairing_uri(&host, port, &fingerprint, "000000");
            let modules = pairing::qr_modules(&sample)?;
            let scale = (QR_TARGET / (modules + pairing::QR_QUIET_ZONE * 2)).max(2);
            let side = pairing::qr_side(modules, scale) as i32;
            let below = QR_Y + side;
            let height = below + 154;

            let icon = build_icon(&state.config.data_dir)?;

            let mut window = nwg::Window::default();
            nwg::Window::builder()
                .flags(nwg::WindowFlags::WINDOW)
                .size((WIDTH, height))
                .center(true)
                .title("PC Remote — сопряжение")
                .icon(Some(&icon))
                .build(&mut window)?;

            let mut title_font = nwg::Font::default();
            nwg::Font::builder()
                .family("Segoe UI")
                .size(20)
                .weight(700)
                .build(&mut title_font)?;

            let mut title = nwg::Label::default();
            nwg::Label::builder()
                .parent(&window)
                .text("Подключение телефона")
                .font(Some(&title_font))
                .h_align(nwg::HTextAlign::Center)
                .position((0, 14))
                .size((WIDTH, 30))
                .build(&mut title)?;

            let mut qr_frame = nwg::ImageFrame::default();
            nwg::ImageFrame::builder()
                .parent(&window)
                .position(((WIDTH - side) / 2, QR_Y))
                .size((side, side))
                .build(&mut qr_frame)?;

            let mut status = nwg::Label::default();
            nwg::Label::builder()
                .parent(&window)
                .text("Ожидание телефона")
                .h_align(nwg::HTextAlign::Center)
                .position((16, below + 12))
                .size((WIDTH - 32, 20))
                .build(&mut status)?;

            let mut address = nwg::Label::default();
            nwg::Label::builder()
                .parent(&window)
                .text("")
                .h_align(nwg::HTextAlign::Center)
                .position((16, below + 36))
                .size((WIDTH - 32, 20))
                .build(&mut address)?;

            let mut hint = nwg::Label::default();
            nwg::Label::builder()
                .parent(&window)
                .text("Откройте PC Remote на телефоне и отсканируйте код. Код одноразовый.")
                .h_align(nwg::HTextAlign::Center)
                .position((16, below + 62))
                .size((WIDTH - 32, 36))
                .build(&mut hint)?;

            let mut new_code_btn = nwg::Button::default();
            nwg::Button::builder()
                .parent(&window)
                .text("Новый код")
                .position((16, below + 108))
                .size((128, 32))
                .build(&mut new_code_btn)?;

            let mut folder_btn = nwg::Button::default();
            nwg::Button::builder()
                .parent(&window)
                .text("Папка данных")
                .position((152, below + 108))
                .size((120, 32))
                .build(&mut folder_btn)?;

            let mut hide_btn = nwg::Button::default();
            nwg::Button::builder()
                .parent(&window)
                .text("Свернуть в трей")
                .position((280, below + 108))
                .size((124, 32))
                .build(&mut hide_btn)?;

            let tray = build_tray(&window, &icon)?;

            let mut menu = nwg::Menu::default();
            nwg::Menu::builder()
                .popup(true)
                .parent(&window)
                .build(&mut menu)?;

            let mut item_show = nwg::MenuItem::default();
            nwg::MenuItem::builder()
                .text("Показать QR-код")
                .parent(&menu)
                .build(&mut item_show)?;

            let mut item_folder = nwg::MenuItem::default();
            nwg::MenuItem::builder()
                .text("Открыть папку данных")
                .parent(&menu)
                .build(&mut item_folder)?;

            let mut item_send = nwg::MenuItem::default();
            nwg::MenuItem::builder()
                .text("Отправить файл на телефон…")
                .parent(&menu)
                .build(&mut item_send)?;

            let mut item_exit = nwg::MenuItem::default();
            nwg::MenuItem::builder()
                .text("Выход")
                .parent(&menu)
                .build(&mut item_exit)?;

            let mut item_autostart = nwg::MenuItem::default();
            nwg::MenuItem::builder()
                .text("Запускать при входе в Windows")
                .check(crate::autostart::is_enabled())
                .parent(&menu)
                .build(&mut item_autostart)?;

            let mut item_unpair = nwg::MenuItem::default();
            nwg::MenuItem::builder()
                .text("Отвязать все телефоны…")
                .parent(&menu)
                .build(&mut item_unpair)?;

            // A received file gets its own small window: a tray balloon has no
            // buttons and a Windows toast needs an installed app identity.
            let mut file_window = nwg::Window::default();
            nwg::Window::builder()
                .flags(nwg::WindowFlags::WINDOW)
                .topmost(true)
                .size((FILE_WIDTH, FILE_HEIGHT))
                .position((0, 0))
                .title("PC Remote — получен файл")
                .icon(Some(&icon))
                .build(&mut file_window)?;

            let mut file_title = nwg::Label::default();
            nwg::Label::builder()
                .parent(&file_window)
                .text("Получен файл от телефона")
                .font(Some(&title_font))
                .position((16, 12))
                .size((FILE_WIDTH - 32, 26))
                .build(&mut file_title)?;

            let mut file_name = nwg::Label::default();
            nwg::Label::builder()
                .parent(&file_window)
                .text("")
                .position((16, 44))
                .size((FILE_WIDTH - 32, 22))
                .build(&mut file_name)?;

            let mut file_open_btn = nwg::Button::default();
            nwg::Button::builder()
                .parent(&file_window)
                .text("Просмотреть")
                .position((16, FILE_HEIGHT - 48))
                .size((124, 32))
                .build(&mut file_open_btn)?;

            let mut file_folder_btn = nwg::Button::default();
            nwg::Button::builder()
                .parent(&file_window)
                .text("Открыть папку")
                .position((148, FILE_HEIGHT - 48))
                .size((120, 32))
                .build(&mut file_folder_btn)?;

            let mut file_close_btn = nwg::Button::default();
            nwg::Button::builder()
                .parent(&file_window)
                .text("Закрыть")
                .position((276, FILE_HEIGHT - 48))
                .size((68, 32))
                .build(&mut file_close_btn)?;

            let mut file_notice = nwg::Notice::default();
            nwg::Notice::builder()
                .parent(&file_window)
                .build(&mut file_notice)?;

            // The sending window shows a progress bar: the tray picks the
            // latest push progress up on every tick.
            let mut send_window = nwg::Window::default();
            nwg::Window::builder()
                .flags(nwg::WindowFlags::WINDOW)
                .topmost(true)
                .size((SEND_WIDTH, SEND_HEIGHT))
                .position((0, 0))
                .title("PC Remote — отправка файла")
                .icon(Some(&icon))
                .build(&mut send_window)?;

            let mut send_title = nwg::Label::default();
            nwg::Label::builder()
                .parent(&send_window)
                .text("Отправка файла на телефон")
                .font(Some(&title_font))
                .position((16, 12))
                .size((SEND_WIDTH - 32, 26))
                .build(&mut send_title)?;

            let mut send_name = nwg::Label::default();
            nwg::Label::builder()
                .parent(&send_window)
                .text("")
                .position((16, 42))
                .size((SEND_WIDTH - 32, 22))
                .build(&mut send_name)?;

            let mut send_bar = nwg::ProgressBar::default();
            nwg::ProgressBar::builder()
                .parent(&send_window)
                .range(0..100)
                .position((16, 68))
                .size((SEND_WIDTH - 32, 16))
                .build(&mut send_bar)?;

            let mut send_status = nwg::Label::default();
            nwg::Label::builder()
                .parent(&send_window)
                .text("")
                .position((16, 90))
                .size((SEND_WIDTH - 32, 20))
                .build(&mut send_status)?;

            let send_rx = state.subscribe_push_progress();

            let received: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
            let sender = file_notice.sender();
            let slot = Arc::clone(&received);
            let watcher = std::thread::Builder::new()
                .name("pc-remote-alerts".into())
                .spawn(move || {
                    while let Ok(path) = alerts.recv() {
                        if let Ok(mut slot) = slot.lock() {
                            *slot = Some(path);
                        }
                        sender.notice();
                    }
                });
            if let Err(err) = watcher {
                tracing::warn!(%err, "failed to watch for received files");
            }

            let mut ticker = nwg::AnimationTimer::default();
            nwg::AnimationTimer::builder()
                .parent(&window)
                .interval(std::time::Duration::from_millis(500))
                .active(true)
                .build(&mut ticker)?;

            // A second server process asks through this notice to show the
            // window of the instance that already owns the port.
            let mut notice = nwg::Notice::default();
            nwg::Notice::builder().parent(&window).build(&mut notice)?;
            if let Some(event) = show {
                let sender = notice.sender();
                let watcher = std::thread::Builder::new()
                    .name("pc-remote-show".into())
                    .spawn(move || {
                        while event.wait() {
                            sender.notice();
                        }
                    });
                if let Err(err) = watcher {
                    tracing::warn!(%err, "failed to watch for a second server instance");
                }
            }

            let ui = Rc::new(Self {
                window,
                qr_frame,
                title,
                status,
                address,
                hint,
                new_code_btn,
                folder_btn,
                hide_btn,
                tray: RefCell::new(tray),
                tray_retry: Cell::new(TRAY_REGISTER_RETRY_LIMIT),
                menu,
                item_show,
                item_folder,
                item_send,
                item_autostart,
                item_unpair,
                item_exit,
                ticker,
                file_window,
                file_name,
                file_open_btn,
                file_folder_btn,
                file_close_btn,
                file_notice,
                received,
                current_file: RefCell::new(None),
                file_handler: RefCell::new(None),
                send_window,
                send_name,
                send_bar,
                send_status,
                send_handler: RefCell::new(None),
                send_rx: RefCell::new(send_rx),
                send_hide_ticks: Cell::new(0),
                notice,
                icon,
                title_font,
                bitmap: RefCell::new(None),
                handler: RefCell::new(None),
                raw_handler: RefCell::new(None),
                state,
                host,
                fingerprint,
                scale,
                quit: RefCell::new(Some(quit)),
            });

            let weak = Rc::downgrade(&ui);
            let handler =
                nwg::full_bind_event_handler(&ui.window.handle, move |evt, data, handle| {
                    if let Some(ui) = weak.upgrade() {
                        ui.on_event(evt, &data, handle);
                    }
                });
            *ui.handler.borrow_mut() = Some(handler);

            let file_weak = Rc::downgrade(&ui);
            let file_handler =
                nwg::full_bind_event_handler(&ui.file_window.handle, move |evt, data, handle| {
                    if let Some(ui) = file_weak.upgrade() {
                        ui.on_file_event(evt, &data, handle);
                    }
                });
            *ui.file_handler.borrow_mut() = Some(file_handler);

            let send_weak = Rc::downgrade(&ui);
            let send_handler =
                nwg::full_bind_event_handler(&ui.send_window.handle, move |evt, data, handle| {
                    if let Some(ui) = send_weak.upgrade() {
                        ui.on_send_event(evt, &data, handle);
                    }
                });
            *ui.send_handler.borrow_mut() = Some(send_handler);

            // Explorer destroys all tray icons when it restarts. Windows
            // broadcasts TaskbarCreated to top-level windows so applications
            // can register their icon again; native-windows-gui does not do
            // this itself.
            let tray_weak = Rc::downgrade(&ui);
            let taskbar_created = taskbar_created_message();
            if taskbar_created == 0 {
                tracing::warn!("failed to register the TaskbarCreated window message");
            } else {
                match nwg::bind_raw_event_handler(
                    &ui.window.handle,
                    TASKBAR_CREATED_HANDLER_ID,
                    move |_hwnd, msg, _wparam, _lparam| {
                        if msg == taskbar_created {
                            if let Some(ui) = tray_weak.upgrade() {
                                tracing::info!("Explorer restarted; rebuilding the tray icon");
                                ui.restore_tray();
                                ui.tray_retry.set(TRAY_REGISTER_RETRY_LIMIT);
                            }
                        }
                        None
                    },
                ) {
                    Ok(handler) => *ui.raw_handler.borrow_mut() = Some(handler),
                    Err(err) => {
                        tracing::warn!(%err, "failed to watch for Explorer restarts")
                    }
                }
            }

            ui.address
                .set_text(&format!("{}:{}", ui.host, ui.state.config.port));
            ui.toast("Сервер запущен. QR-код сопряжения — в меню трея.");
            Ok(ui)
        }

        fn on_event(&self, evt: nwg::Event, data: &nwg::EventData, handle: nwg::ControlHandle) {
            use nwg::Event as E;
            match evt {
                E::OnWindowClose => {
                    if let nwg::EventData::OnWindowClose(close) = data {
                        close.close(false);
                    }
                    self.hide_window();
                }
                E::OnButtonClick => {
                    if handle == self.new_code_btn.handle {
                        self.open_code();
                    } else if handle == self.folder_btn.handle {
                        self.open_data_dir();
                    } else if handle == self.hide_btn.handle {
                        self.hide_window();
                    }
                }
                E::OnMenuItemSelected => {
                    if handle == self.item_show.handle {
                        self.show_window();
                    } else if handle == self.item_folder.handle {
                        self.open_data_dir();
                    } else if handle == self.item_send.handle {
                        self.send_file_to_phone();
                    } else if handle == self.item_autostart.handle {
                        self.toggle_autostart();
                    } else if handle == self.item_unpair.handle {
                        self.unpair_all();
                    } else if handle == self.item_exit.handle {
                        self.exit();
                    }
                }
                E::OnContextMenu => {
                    if handle == self.tray.borrow().handle {
                        let (x, y) = nwg::GlobalCursor::position();
                        self.menu.popup(x, y);
                    }
                }
                E::OnMousePress(nwg::MousePressEvent::MousePressLeftUp) => {
                    if handle == self.tray.borrow().handle {
                        self.show_window();
                    }
                }
                E::OnTimerTick => {
                    if handle == self.ticker.handle {
                        self.tick();
                    }
                }
                E::OnNotice => self.show_window(),
                _ => {}
            }
        }

        /// Shows the window with a live pairing code, opening one if needed.
        fn show_window(&self) {
            self.ensure_code();
            self.refresh();
            self.window.set_visible(true);
            self.window.set_focus();
        }

        /// Hides the window and closes the pairing window with it.
        fn hide_window(&self) {
            self.window.set_visible(false);
            self.state.pairing.close();
        }

        fn open_code(&self) {
            self.state.pairing.open();
            self.refresh();
        }

        /// Re-adds the icon after Explorer has recreated the taskbar.
        fn restore_tray(&self) {
            // Delete the old notification before adding the new one: both use
            // the same window and icon id, so NIM_ADD would fail while the old
            // entry still exists.
            *self.tray.borrow_mut() = nwg::TrayNotification::default();
            match build_tray(&self.window, &self.icon) {
                Ok(tray) => {
                    *self.tray.borrow_mut() = tray;
                    tracing::debug!("tray notification rebuilt");
                }
                Err(err) => tracing::warn!(%err, "failed to restore the tray icon"),
            }
        }

        fn ensure_code(&self) {
            if self.state.pairing.status().is_none() {
                self.state.pairing.open();
            }
        }

        /// Re-registers the icon if the shell was not ready when the window
        /// was created. NWG ignores the result of NIM_ADD, so without this a
        /// start at sign-in can leave the server running without a tray icon.
        fn ensure_tray_registered(&self) {
            if self.tray_retry.get() == 0 {
                return;
            }
            if tray_icon_registered(&self.window) {
                self.tray_retry.set(0);
                return;
            }

            let remaining = self.tray_retry.get() - 1;
            self.tray_retry.set(remaining);
            if remaining == TRAY_REGISTER_RETRY_LIMIT - 1 {
                tracing::warn!("tray icon is not registered yet; retrying");
            }
            self.restore_tray();
            if remaining == 0 {
                tracing::error!("tray icon registration failed; showing the pairing window");
                self.show_window();
            }
        }

        fn tick(&self) {
            self.ensure_tray_registered();
            self.poll_send_progress();
            self.tick_send_window();
            if !self.window.visible() {
                return;
            }
            if self.state.pairing.status().is_none() {
                // The code expired or was used: keep a scannable code on screen.
                self.state.pairing.open();
                self.refresh();
                return;
            }
            self.update_labels();
        }

        /// Moves the send progress bar from the latest server report.
        fn poll_send_progress(&self) {
            let mut rx = self.send_rx.borrow_mut();
            if !rx.has_changed().unwrap_or(false) {
                return;
            }
            let progress = rx.borrow_and_update().clone();
            drop(rx);
            let Some(progress) = progress else {
                return;
            };
            let percent = if progress.total == 0 {
                0
            } else {
                (progress.sent.saturating_mul(100) / progress.total).min(100) as u32
            };
            self.send_name.set_text(&progress.name);
            self.send_bar.set_pos(percent);
            if progress.sent >= progress.total {
                self.send_status.set_text("Файл отправлен на телефон.");
                self.send_hide_ticks.set(SEND_DONE_TICKS);
            } else {
                self.send_status.set_text(&format!(
                    "{} из {} · {} %",
                    format_size(progress.sent),
                    format_size(progress.total),
                    percent
                ));
                self.send_hide_ticks.set(SEND_STALE_TICKS);
            }
            self.position_send_window();
            if !self.send_window.visible() {
                self.send_window.set_visible(true);
            }
        }

        /// Counts down after the last report and hides the send window.
        fn tick_send_window(&self) {
            if !self.send_window.visible() {
                return;
            }
            let remaining = self.send_hide_ticks.get();
            if remaining == 0 {
                self.send_window.set_visible(false);
            } else {
                self.send_hide_ticks.set(remaining - 1);
            }
        }

        fn update_labels(&self) {
            self.address
                .set_text(&format!("{}:{}", self.host, self.state.config.port));
            match self.state.pairing.status() {
                Some(status) => {
                    self.status.set_text(&format!(
                        "Ожидание телефона · код действует {}",
                        format_remaining(status.remaining)
                    ));
                }
                None => {
                    self.status.set_text("Код истёк — нажмите «Новый код».");
                }
            }
        }

        fn refresh(&self) {
            self.update_labels();
            let Some(status) = self.state.pairing.status() else {
                self.qr_frame.set_bitmap(None);
                return;
            };
            let uri = pairing::pairing_uri(
                &self.host,
                self.state.config.port,
                &self.fingerprint,
                &status.code,
            );
            let image = match pairing::bmp_image(&uri, self.scale) {
                Ok(image) => image,
                Err(err) => {
                    tracing::warn!(%err, "failed to render the pairing QR");
                    return;
                }
            };
            match nwg::Bitmap::from_bin(&image.bytes) {
                Ok(bitmap) => {
                    self.qr_frame.set_bitmap(Some(&bitmap));
                    // ImageFrame::set_bitmap releases the previous handle.
                    if let Some(previous) = self.bitmap.replace(Some(bitmap)) {
                        std::mem::forget(previous);
                    }
                }
                Err(err) => tracing::warn!(%err, "failed to load the pairing QR bitmap"),
            }
        }

        fn open_data_dir(&self) {
            let dir = &self.state.config.data_dir;
            if let Err(err) = std::process::Command::new("explorer").arg(dir).spawn() {
                tracing::warn!(%err, "failed to open the data folder");
            }
        }

        /// Registers or removes the per-user autostart entry.
        fn toggle_autostart(&self) {
            let result = if crate::autostart::is_enabled() {
                crate::autostart::disable().map(|()| false)
            } else {
                crate::autostart::enable(false).map(|_| true)
            };
            match result {
                Ok(state) => {
                    self.item_autostart.set_checked(state);
                    self.toast(if state {
                        "Сервер будет запускаться при входе в Windows."
                    } else {
                        "Автозапуск при входе выключен."
                    });
                }
                Err(err) => {
                    tracing::warn!(%err, "failed to change autostart");
                    self.item_autostart
                        .set_checked(crate::autostart::is_enabled());
                    self.toast("Не удалось изменить автозапуск.");
                }
            }
        }

        /// Revokes every device token after an explicit confirmation.
        fn unpair_all(&self) {
            if !confirm_unpair_all() {
                return;
            }
            match self.state.auth.remove_all_devices() {
                Ok(()) => {
                    self.toast("Все телефоны отвязаны. Новое подключение потребует QR-код.");
                }
                Err(err) => {
                    tracing::warn!(%err, "failed to revoke paired devices");
                    self.toast("Не удалось отвязать телефоны.");
                }
            }
        }

        /// Handles clicks in the "file received" window.
        fn on_file_event(
            &self,
            evt: nwg::Event,
            data: &nwg::EventData,
            handle: nwg::ControlHandle,
        ) {
            use nwg::Event as E;
            match evt {
                E::OnNotice => self.show_file_notice(),
                E::OnWindowClose => {
                    // Hide, not close: the same window announces the next file.
                    if let nwg::EventData::OnWindowClose(close) = data {
                        close.close(false);
                    }
                    self.file_window.set_visible(false);
                }
                E::OnButtonClick => {
                    if handle == self.file_open_btn.handle {
                        self.open_received(true);
                    } else if handle == self.file_folder_btn.handle {
                        self.open_received(false);
                    } else if handle == self.file_close_btn.handle {
                        self.file_window.set_visible(false);
                    }
                }
                _ => {}
            }
        }

        /// Handles the close button of the "file sending" window.
        fn on_send_event(
            &self,
            evt: nwg::Event,
            data: &nwg::EventData,
            _handle: nwg::ControlHandle,
        ) {
            if evt == nwg::Event::OnWindowClose {
                if let nwg::EventData::OnWindowClose(close) = data {
                    close.close(false);
                }
                self.send_window.set_visible(false);
            }
        }

        /// Shows the window for the newest received file in the lower right.
        fn show_file_notice(&self) {
            let Some(path) = self.received.lock().ok().and_then(|mut slot| slot.take()) else {
                return;
            };
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            self.file_name.set_text(&name);
            *self.current_file.borrow_mut() = Some(path);
            self.position_file_window();
            self.file_window.set_visible(true);
            self.file_window.set_focus();
        }

        /// Places the window above the clock, so it does not cover the tray.
        fn position_file_window(&self) {
            self.position_bottom_right(&self.file_window, FILE_WIDTH, FILE_HEIGHT, 80);
        }

        /// Places the send window, above the received-file window if both show.
        fn position_send_window(&self) {
            let bottom = if self.file_window.visible() {
                80 + FILE_HEIGHT + 8
            } else {
                80
            };
            self.position_bottom_right(&self.send_window, SEND_WIDTH, SEND_HEIGHT, bottom);
        }

        /// Moves `window` to the lower right corner, `bottom` pixels above it.
        fn position_bottom_right(
            &self,
            window: &nwg::Window,
            width: i32,
            height: i32,
            bottom: i32,
        ) {
            use windows::Win32::UI::WindowsAndMessaging::{
                GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN,
            };
            // SAFETY: both metrics are screen sizes and take no parameters.
            let (screen_width, screen_height) =
                unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
            let x = (screen_width - width - 24).max(0);
            let y = (screen_height - height - bottom).max(0);
            window.set_position(x, y);
        }

        /// Opens the received file with its default app, or Explorer at the file.
        fn open_received(&self, file: bool) {
            let Some(path) = self.current_file.borrow().clone() else {
                return;
            };
            let result = if file {
                shell_open(&path, None)
            } else {
                // /select highlights the file in its folder; the quotes keep
                // the spaces of "PC Remote" from splitting the argument.
                let arg = format!("/select,\"{}\"", path.display());
                shell_open(Path::new("explorer.exe"), Some(&arg))
            };
            match result {
                Ok(()) => self.file_window.set_visible(false),
                Err(err) => tracing::warn!(%err, "failed to open the received file"),
            }
        }

        /// Asks for one file and sends it to the connected phone.
        fn send_file_to_phone(&self) {
            if !self.state.has_sessions() {
                self.toast("Телефон не подключён.");
                return;
            }
            let mut dialog = nwg::FileDialog::default();
            if let Err(err) = nwg::FileDialog::builder()
                .title("Отправить файл на телефон")
                .action(nwg::FileDialogAction::Open)
                .build(&mut dialog)
            {
                tracing::warn!(%err, "failed to build the file dialog");
                return;
            }
            if !dialog.run(Some(&self.window)) {
                return;
            }
            let Ok(path) = dialog.get_selected_item() else {
                return;
            };
            match self.state.queue_push(PathBuf::from(path)) {
                Ok(job) => self.toast(&format!("Отправляю «{}» на телефон…", job.name)),
                Err(err) => self.toast(&format!("Не удалось отправить файл: {err}")),
            }
        }

        fn toast(&self, text: &str) {
            let flags = nwg::TrayNotificationFlags::INFO_ICON;
            self.tray
                .borrow()
                .show(text, Some("PC Remote"), Some(flags), Some(&self.icon));
        }

        fn exit(&self) {
            if let Some(quit) = self.quit.borrow_mut().take() {
                let _ = quit.send(());
            }
            nwg::stop_thread_dispatch();
        }
    }

    impl Drop for Ui {
        fn drop(&mut self) {
            if let Some(handler) = self.send_handler.borrow_mut().take() {
                nwg::unbind_event_handler(&handler);
            }
            if let Some(handler) = self.file_handler.borrow_mut().take() {
                nwg::unbind_event_handler(&handler);
            }
            if let Some(handler) = self.raw_handler.borrow_mut().take() {
                let _ = nwg::unbind_raw_event_handler(&handler);
            }
            if let Some(handler) = self.handler.borrow_mut().take() {
                nwg::unbind_event_handler(&handler);
            }
        }
    }

    fn tray_icon_registered(window: &nwg::Window) -> bool {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::{Shell_NotifyIconGetRect, NOTIFYICONIDENTIFIER};

        let Some(hwnd) = window.handle.hwnd() else {
            return false;
        };
        let identifier = NOTIFYICONIDENTIFIER {
            cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: HWND(hwnd.cast()),
            uID: 0,
            guidItem: Default::default(),
        };
        // SAFETY: the identifier is initialized and lives for the call. This
        // also succeeds for an icon hidden in the Windows 11 overflow area.
        unsafe { Shell_NotifyIconGetRect(&identifier).is_ok() }
    }

    fn build_tray(
        window: &nwg::Window,
        icon: &nwg::Icon,
    ) -> Result<nwg::TrayNotification, nwg::NwgError> {
        let mut tray = nwg::TrayNotification::default();
        nwg::TrayNotification::builder()
            .parent(window)
            .icon(Some(icon))
            .tip(Some(TRAY_TIP))
            .build(&mut tray)?;
        Ok(tray)
    }

    /// Returns the message Windows broadcasts to top-level windows after the
    /// taskbar is recreated. Zero means registration failed.
    fn taskbar_created_message() -> u32 {
        use windows::core::PCWSTR;
        use windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;

        let name: Vec<u16> = "TaskbarCreated\0".encode_utf16().collect();
        // SAFETY: `name` is NUL-terminated and outlives the call.
        unsafe { RegisterWindowMessageW(PCWSTR(name.as_ptr())) }
    }

    /// Native yes/no prompt; the tray window is not a parent, so the dialog is
    /// top-level and cannot be hidden behind the tray.
    fn confirm_unpair_all() -> bool {
        use windows::core::PCWSTR;
        use windows::Win32::UI::WindowsAndMessaging::{
            MessageBoxW, IDYES, MB_ICONWARNING, MB_YESNO,
        };

        fn wide(text: &str) -> Vec<u16> {
            text.encode_utf16().chain(std::iter::once(0)).collect()
        }

        let title = wide("PC Remote");
        let text = wide(
            "Отвязать все телефоны?\n\nСохранённые токены будут удалены, и каждому телефону\nпотребуется заново отсканировать QR-код.",
        );
        // SAFETY: both strings are NUL-terminated and outlive the call.
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(text.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_YESNO | MB_ICONWARNING,
            ) == IDYES
        }
    }

    fn format_remaining(remaining: std::time::Duration) -> String {
        let seconds = remaining.as_secs() + 1;
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }

    /// Short byte count for the progress window: "1.2 МБ".
    fn format_size(bytes: u64) -> String {
        const KB: u64 = 1024;
        const MB: u64 = KB * 1024;
        if bytes >= MB {
            format!("{:.1} МБ", bytes as f64 / MB as f64)
        } else if bytes >= KB {
            format!("{:.1} КБ", bytes as f64 / KB as f64)
        } else {
            format!("{bytes} Б")
        }
    }

    /// Opens a file or runs a program through the shell, so a document starts
    /// in the app registered for its type instead of being executed itself.
    fn shell_open(target: &Path, params: Option<&str>) -> std::io::Result<()> {
        use windows::core::{w, HSTRING, PCWSTR};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let file = HSTRING::from(target);
        let parameters = params.map(HSTRING::from);
        let parameters = parameters
            .as_ref()
            .map(|p| PCWSTR(p.as_ptr()))
            .unwrap_or(PCWSTR::null());
        // SAFETY: HSTRINGs are NUL-terminated and live for the call.
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                &file,
                parameters,
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        // ShellExecuteW returns a value above 32 on success.
        if result.0 as isize > 32 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Writes the tray icon next to the certificates and loads it back.
    fn build_icon(data_dir: &Path) -> anyhow::Result<nwg::Icon> {
        let path = data_dir.join("tray.ico");
        std::fs::write(&path, icon_ico())
            .map_err(|err| anyhow::anyhow!("failed to write {}: {err}", path.display()))?;
        nwg::Icon::from_file(&path.to_string_lossy(), true)
            .map_err(|err| anyhow::anyhow!("failed to load {}: {err}", path.display()))
    }

    /// 32×32 ICO drawn as a QR code: three finder squares on a rounded tile.
    fn icon_ico() -> Vec<u8> {
        const SIZE: u32 = 32;
        const MASK_ROW_BYTES: u32 = 4;

        let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);
        // ICO bitmaps are stored bottom-up, like BMPs.
        for y in (0..SIZE).rev() {
            for x in 0..SIZE {
                let [r, g, b, a] = icon_pixel(x, y);
                pixels.extend_from_slice(&[b, g, r, a]);
            }
        }
        let mask = vec![0u8; (MASK_ROW_BYTES * SIZE) as usize];

        let mut dib = Vec::with_capacity(40 + pixels.len() + mask.len());
        dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
        dib.extend_from_slice(&(SIZE as i32).to_le_bytes()); // biWidth
        dib.extend_from_slice(&((SIZE * 2) as i32).to_le_bytes()); // biHeight (XOR + AND)
        dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
        dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
        dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        dib.extend_from_slice(&((pixels.len() + mask.len()) as u32).to_le_bytes());
        for _ in 0..4 {
            dib.extend_from_slice(&0i32.to_le_bytes()); // resolution, palette size
        }
        dib.extend_from_slice(&pixels);
        dib.extend_from_slice(&mask);

        let mut ico = Vec::with_capacity(22 + dib.len());
        ico.extend_from_slice(&0u16.to_le_bytes()); // reserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // type: icon
        ico.extend_from_slice(&1u16.to_le_bytes()); // image count
        ico.push(SIZE as u8); // width
        ico.push(SIZE as u8); // height
        ico.push(0); // palette size
        ico.push(0); // reserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        ico.extend_from_slice(&(dib.len() as u32).to_le_bytes());
        ico.extend_from_slice(&22u32.to_le_bytes()); // image offset
        ico.extend_from_slice(&dib);
        ico
    }

    fn icon_pixel(x: u32, y: u32) -> [u8; 4] {
        const TILE: [u8; 4] = [241, 245, 249, 255];
        const INK: [u8; 4] = [15, 23, 42, 255];
        const CLEAR: [u8; 4] = [0, 0, 0, 0];

        // Rounded 32×32 tile with a 7 px corner radius.
        let radius = 7.0;
        let (cx, cy) = (x as f64 + 0.5, y as f64 + 0.5);
        let dx = (cx - 16.0).abs() - (16.0 - radius);
        let dy = (cy - 16.0).abs() - (16.0 - radius);
        let outside = if dx > 0.0 && dy > 0.0 {
            dx * dx + dy * dy > radius * radius
        } else {
            dx.max(dy) > radius
        };
        if outside {
            return CLEAR;
        }

        // Three finder squares, arranged like a QR code.
        for &(ox, oy) in &[(5u32, 5u32), (18, 5), (5, 18)] {
            if x >= ox && x < ox + 9 && y >= oy && y < oy + 9 {
                let (ix, iy) = (x - ox, y - oy);
                let border = ix < 2 || iy < 2 || ix >= 7 || iy >= 7;
                let center = (3..6).contains(&ix) && (3..6).contains(&iy);
                return if border || center { INK } else { TILE };
            }
        }

        // A couple of data modules in the free corner.
        let module = |x: u32, y: u32| (x >= 19 && y >= 19) && ((x + y) % 4 < 2);
        if x >= 19 && y >= 19 && module(x, y) {
            return INK;
        }
        TILE
    }
}

#[cfg(windows)]
use imp::run;
