//! Minimal multilingual support for Mimshel (i18n-en-ru-zh).
//!
//! Design notes (deliberately small, no gettext):
//! * One static table: `key -> (en, ru, zh, zh_tw)` in [`t`]. Russian strings are
//!   the upstream originals, kept verbatim as `ru`, so a `ru` user sees
//!   exactly what upstream showed.
//! * [`Language`] is resolved, never guessed: the config default is
//!   `en` (v2 user decision); `auto` is an explicit opt-in that follows
//!   the system locale (see `from_env` for the zh_TW / zh_CN mapping).
//!   A locale that is not `en`/`ru`/`zh`/`zh_TW` falls back to `en`.
//!   An explicit value in config always wins over the locale.
//! * Callers pass a resolved [`Language`] in; there is no global mutable
//!   locale state, so the daemon can reload on `mimshel apply` simply by
//!   re-reading config.
//! * Only the most visible UI strings are in this table (see
//!   `docs/i18n.md` for the translated / not-yet-translated lists).
//!   Everything else still uses the upstream Russian literals — see
//!   `TODO-I18N` in that doc. Do not claim the whole UI is translated.
//!
//! Chinese has two columns: Simplified `zh` (zh-CN wording, e.g. 废纸篓,
//! 文件管理器, 搜索) and Traditional `zh_TW` (Taiwan wording, e.g. 垃圾桶,
//! 檔案管理員, 搜尋). Japanese is explicitly out of scope (user decision
//! 2026-10-27: Traditional yes, Japanese no).

use std::env;

/// Interface language. `Auto` means "follow the system locale" (explicit
/// opt-in only; the config default in v2 is `En`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    /// Follow the system locale (config default).
    #[default]
    Auto,
    En,
    Ru,
    Zh,
    ZhTw,
}

impl Language {
    /// Config-file word for this language (`auto` / `en` / `ru` / `zh` / `zh_TW`).
    pub fn name(self) -> &'static str {
        match self {
            Language::Auto => "auto",
            Language::En => "en",
            Language::Ru => "ru",
            Language::Zh => "zh",
            Language::ZhTw => "zh_TW",
        }
    }

    /// Parse a config word. Unknown words are `None` (caller keeps the
    /// previous value, which is `en` by default in v2).
    pub fn parse(s: &str) -> Option<Language> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Language::Auto),
            "en" | "eng" | "english" => Some(Language::En),
            "ru" | "rus" | "russian" => Some(Language::Ru),
            "zh" | "chi" | "chinese" | "simplified" | "zh-cn" | "zh_cn" | "zh-sg" | "zh_sg" => {
                Some(Language::Zh)
            }
            "zh-tw" | "zh_tw" | "zh-hk" | "zh_hk" | "traditional" => Some(Language::ZhTw),
            _ => None,
        }
    }

    /// Language from the system locale (`auto` mode only).
    ///
    /// Checks `LANGUAGE`, then `LANG`, then `LC_ALL`, then `LC_MESSAGES`
    /// (first entry of a `:`-separated list, lowercased, `_` kept).
    /// Mapping (user decision 2026-10-27):
    /// `zh_TW` / `zh_HK` -> `ZhTw`; `zh_CN` / `zh_SG` / bare `zh` -> `Zh`;
    /// `ru_*` -> `Ru`; `en_*` -> `En`; anything else (including C/POSIX)
    /// -> `En`.
    pub fn from_env() -> Language {
        // The order the C library uses: LANGUAGE, then LC_ALL over
        // LC_MESSAGES over LANG. With LANG first a session with
        // LANG=en_US and LC_MESSAGES=ru_RU had an English interface and
        // Russian program names.
        for key in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(v) = env::var(key)
                && !v.is_empty()
            {
                let first = v.split(':').next().unwrap_or("").trim();
                let code = first
                    .split(['.', '@'])
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                return match code.as_str() {
                    "zh_tw" | "zh_hk" => Language::ZhTw,
                    "zh_cn" | "zh_sg" | "zh" => Language::Zh,
                    _ => {
                        let lang = code.split('_').next().unwrap_or("");
                        match lang {
                            "ru" => Language::Ru,
                            "zh" => Language::Zh,
                            "en" => Language::En,
                            // C / POSIX / anything else: English fallback.
                            _ => Language::En,
                        }
                    }
                };
            }
        }
        Language::En
    }

    /// Resolve `auto` via the system locale; explicit values pass through.
    pub fn resolve(self) -> Language {
        match self {
            Language::Auto => Language::from_env(),
            other => other,
        }
    }

    /// Translate `key` for this (possibly `auto`) language.
    pub fn text(self, key: &str) -> &str {
        t(self.resolve(), key)
    }
}

/// Language from the on-disk config file (`[look] language = ...`),
/// falling back to English. Used by processes that run outside the
/// daemon (guard, `mimshel action`, sound watcher) and therefore do not
/// already have a resolved language in hand.
pub fn language_from_config() -> Language {
    // The same file every other part reads (MIMSHEL_CONFIG,
    // XDG_CONFIG_HOME), and only `language` of the `[look]` section: any
    // line of any section starting with that word used to be taken.
    let mut look = false;
    if let Some(text) = crate::config::path().and_then(|p| std::fs::read_to_string(p).ok()) {
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                look = line == "[look]";
            } else if look
                && let Some((key, v)) = line.split_once('=')
                && key.trim() == "language"
            {
                let v = v.split('#').next().unwrap_or("").trim().trim_matches('"');
                if let Some(lang) = Language::parse(v) {
                    return lang;
                }
            }
        }
    }
    Language::En
}

/// Translate `key` for a resolved language.
///
/// Unknown keys fall back to the key itself (never an empty string), so a
/// missing translation is visible in review instead of silently blank.
pub fn t(lang: Language, key: &str) -> &str {
    let lang = lang.resolve();
    let (en, ru, zh, zh_tw) = match key {
        // --- App names (also used as Config rename defaults) ---
        "app.terminal" => ("Terminal", "Терминал", "终端", "終端機"),
        "app.file_manager" => ("File Manager", "Проводник", "文件管理器", "檔案管理員"),
        "app.xfce_terminal" => ("Xfce Terminal", "Терминал Xfce", "Xfce 终端", "Xfce 終端機"),
        "app.text_editor" => ("Text Editor", "Блокнот", "文本编辑器", "文字編輯器"),
        "app.settings" => ("Settings", "Системные настройки", "系统设置", "系統設定"),
        "app.task_manager" => (
            "System Monitor",
            "Мониторинг системы",
            "系统监视器",
            "系統監控",
        ),
        "app.home" => ("Home", "Домашняя папка", "主文件夹", "家目錄"),
        // --- App menu (top-bar app name menu) ---
        "menu.minimize" => ("Minimize", "Свернуть", "最小化", "最小化"),
        // --- Control center ---
        "control.network" => ("Network", "Сеть", "网络", "網路"),
        "control.on" => ("On", "Включён", "已开启", "已開啟"),
        "control.off" => ("Off", "Выключен", "已关闭", "已關閉"),
        "control.not_connected" => ("Not connected", "Не подключено", "未连接", "未連線"),
        "control.unavailable" => ("Unavailable", "Недоступен", "不可用", "無法使用"),
        "control.dnd1" => ("Do Not", "Не", "请勿", "請勿"),
        "control.dnd2" => ("Disturb", "беспокоить", "打扰", "打擾"),
        "control.display" => ("Display", "Дисплей", "显示器", "顯示器"),
        "osd.brightness" => ("Brightness", "Яркость", "亮度", "亮度"),
        "osd.muted" => ("Muted", "Звук выключен", "已静音", "已靜音"),
        "control.sound" => ("Sound", "Звук", "声音", "聲音"),
        "control.hidden_icons" => (
            "Hidden icons — drag up to restore",
            "Скрытые значки — тяните наверх",
            "隐藏的图标 — 拖回菜单栏",
            "隱藏的圖示 — 拖回選單列",
        ),
        // --- Network panel ---
        "net.network" => ("Network", "Сеть", "网络", "網路"),
        "net.wired" => ("Wired network", "Проводная сеть", "有线网络", "有線網路"),
        "net.wifi_networks" => ("Wi-Fi networks", "Сети Wi-Fi", "Wi-Fi 网络", "Wi-Fi 網路"),
        "net.searching" => (
            "Searching for networks…",
            "Поиск сетей…",
            "正在搜索网络…",
            "正在搜尋網路…",
        ),
        "net.no_networks" => (
            "No networks nearby",
            "Сетей рядом не найдено",
            "附近没有网络",
            "附近沒有網路",
        ),
        "net.wifi_off" => (
            "Wi-Fi is off",
            "Wi-Fi выключен",
            "Wi-Fi 已关闭",
            "Wi-Fi 已關閉",
        ),
        "net.no_devices" => (
            "No network devices",
            "Нет сетевых устройств",
            "没有网络设备",
            "沒有網路裝置",
        ),
        "net.cable_unplugged" => (
            "Cable unplugged",
            "Кабель не подключён",
            "网线未连接",
            "網路線未連接",
        ),
        "net.connected" => ("Connected", "Подключено", "已连接", "已連線"),
        "net.connecting" => ("Connecting…", "Подключение…", "正在连接…", "正在連線…"),
        "net.settings" => (
            "Network Settings…",
            "Настройки сети…",
            "网络设置…",
            "網路設定…",
        ),
        // --- Bluetooth panel ---
        "bt.my_devices" => ("My devices", "Мои устройства", "我的设备", "我的裝置"),
        "bt.other_devices" => ("Other devices", "Другие устройства", "其他设备", "其他裝置"),
        "bt.searching" => (
            "Searching for devices…",
            "Поиск устройств…",
            "正在搜索设备…",
            "正在搜尋裝置…",
        ),
        "bt.no_devices" => (
            "No devices nearby",
            "Устройств рядом не найдено",
            "附近没有设备",
            "附近沒有裝置",
        ),
        "bt.off" => (
            "Bluetooth is off",
            "Bluetooth выключен",
            "蓝牙已关闭",
            "藍牙已關閉",
        ),
        "bt.disconnecting" => (
            "Disconnecting…",
            "Отключение…",
            "正在断开…",
            "正在中斷連線…",
        ),
        "bt.connecting" => ("Connecting…", "Подключение…", "正在连接…", "正在連線…"),
        "bt.pairing" => ("Pairing…", "Сопряжение…", "正在配对…", "正在配對…"),
        "bt.connected" => ("Connected", "Подключено", "已连接", "已連線"),
        "bt.settings" => (
            "Bluetooth Settings…",
            "Настройки Bluetooth…",
            "蓝牙设置…",
            "藍牙設定…",
        ),
        // --- Sound panel ---
        "sound.title" => ("Sound", "Звук", "声音", "聲音"),
        "sound.off" => ("Off", "выкл.", "关", "關"),
        "sound.apps" => ("Apps", "Программы", "应用", "應用程式"),
        "sound.output" => ("Output", "Выход", "输出", "輸出"),
        "sound.settings" => (
            "Sound Settings…",
            "Настройки звука…",
            "声音设置…",
            "聲音設定…",
        ),
        // --- Battery menu ---
        "battery.title" => ("Battery", "Аккумулятор", "电池", "電池"),
        "battery.fully_charged" => ("Fully charged", "Полностью заряжен", "已充满", "已充滿"),
        "battery.charging_full" => (
            "Charging, full in {t}",
            "Заряжается, до полного {t}",
            "正在充电，{t}后充满",
            "正在充電，{t}後充滿",
        ),
        "battery.charging" => ("Charging", "Заряжается", "正在充电", "正在充電"),
        "battery.on_battery_left" => (
            "On battery, {t} left",
            "От аккумулятора, осталось {t}",
            "使用电池，还剩{t}",
            "使用電池，還剩{t}",
        ),
        "battery.on_battery" => ("On battery", "От аккумулятора", "使用电池", "使用電池"),
        "battery.plugged_not_charging" => (
            "Plugged in, not charging",
            "От сети, не заряжается",
            "已接电源，未充电",
            "已接電源，未充電",
        ),
        "battery.empty" => ("Empty", "Разряжен", "电量耗尽", "電量耗盡"),
        "battery.unknown" => (
            "Status unknown",
            "Состояние неизвестно",
            "状态未知",
            "狀態未知",
        ),
        "battery.time_hour" => ("{n} h", "{n} ч", "{n}小时", "{n}小時"),
        "battery.time_min" => ("{n} min", "{n} мин", "{n}分钟", "{n}分鐘"),
        "battery.less_than_minute" => (
            "less than a minute",
            "меньше минуты",
            "不到一分钟",
            "不到一分鐘",
        ),
        "battery.power_settings" => (
            "Power Settings…",
            "Настройки энергосбережения…",
            "电源设置…",
            "電源設定…",
        ),
        // --- Search / Apps panels ---
        "panel.nothing_found" => (
            "Nothing found",
            "Ничего не найдено",
            "未找到",
            "找不到任何項目",
        ),
        // --- Wallpaper picker ---
        "wallpaper.title" => ("Wallpaper", "Обои", "壁纸", "桌布"),
        "wallpaper.custom" => ("Custom image", "Своя картинка", "自定义图片", "自訂圖片"),
        "wallpaper.pick" => (
            "Choose image…",
            "Выбрать картинку…",
            "选择图片…",
            "選擇圖片…",
        ),
        "wallpaper.space" => ("Space", "Космос", "太空", "太空"),
        "wallpaper.waves" => ("Waves", "Волны", "波浪", "波浪"),
        "wallpaper.aurora" => ("Aurora", "Сияние", "极光", "極光"),
        // --- About window (labels come from setup in Russian; translated at render) ---
        "about.computer" => ("Computer", "Компьютер", "电脑", "電腦"),
        "about.processor" => ("Processor", "Процессор", "处理器", "處理器"),
        "about.memory" => ("Memory", "Память", "内存", "記憶體"),
        "about.graphics" => ("Graphics", "Графика", "显卡", "顯示卡"),
        "about.disk" => ("Disk", "Диск", "磁盘", "磁碟"),
        "about.shell" => ("Shell", "Оболочка", "桌面壳", "桌面殼"),
        "about.screen" => ("Display", "Экран", "屏幕", "螢幕"),
        "about.kernel" => ("Kernel", "Ядро", "内核", "核心"),
        // --- Apple / start menu (top-left logo menu) ---
        "apple.about" => (
            "About This Computer",
            "Об этом компьютере",
            "关于本机",
            "關於這台電腦",
        ),
        "apple.settings" => (
            "System Settings…",
            "Системные настройки…",
            "系统设置…",
            "系統設定…",
        ),
        "apple.forcequit" => (
            "Force Quit…",
            "Принудительно завершить…",
            "强制退出…",
            "強制結束…",
        ),
        "apple.sleep" => ("Sleep", "Режим сна", "睡眠", "睡眠"),
        "apple.restart" => ("Restart…", "Перезагрузить…", "重新启动…", "重新啟動…"),
        "apple.shutdown" => ("Shut Down…", "Выключить…", "关机…", "關機…"),
        "apple.lock" => ("Lock Screen", "Заблокировать экран", "锁定屏幕", "鎖定螢幕"),
        "apple.logout" => ("Log Out…", "Завершить сеанс…", "退出登录…", "登出…"),
        // --- Terminal window menus (macOS-style) ---
        "menu.shell" => ("Shell", "Оболочка", "Shell", "Shell"),
        "menu.edit" => ("Edit", "Правка", "编辑", "編輯"),
        "menu.view" => ("View", "Вид", "显示", "檢視"),
        "menu.window" => ("Window", "Окно", "窗口", "視窗"),
        "term.new_window" => ("New Window", "Новое окно", "新建窗口", "新增視窗"),
        "term.new_tab" => ("New Tab", "Новая вкладка", "新建标签页", "新增分頁"),
        "term.close_tab" => ("Close Tab", "Закрыть вкладку", "关闭标签页", "關閉分頁"),
        "term.close_window" => ("Close Window", "Закрыть окно", "关闭窗口", "關閉視窗"),
        "term.copy" => ("Copy", "Копировать", "复制", "複製"),
        "term.paste" => ("Paste", "Вставить", "粘贴", "貼上"),
        "term.select_all" => ("Select All", "Выделить всё", "全选", "全選"),
        "term.clear_history" => (
            "Clear History",
            "Очистить историю",
            "清除历史记录",
            "清除歷史紀錄",
        ),
        "term.zoom_in" => ("Zoom In", "Крупнее", "放大", "放大"),
        "term.zoom_out" => ("Zoom Out", "Мельче", "缩小", "縮小"),
        "term.zoom_reset" => ("Actual Size", "Обычный размер", "实际大小", "實際大小"),
        "term.next_tab" => (
            "Next Tab",
            "Следующая вкладка",
            "下一个标签页",
            "下一個分頁",
        ),
        "term.prev_tab" => (
            "Previous Tab",
            "Предыдущая вкладка",
            "上一个标签页",
            "上一個分頁",
        ),
        // --- Dock ---
        "dock.trash" => ("Trash", "Корзина", "废纸篓", "垃圾桶"),
        "dock.open" => ("Open", "Открыть", "打开", "開啟"),
        "dock.new_window" => ("New Window", "Новое окно", "新建窗口", "新增視窗"),
        "dock.keep_in_dock" => (
            "Keep in Dock",
            "Оставить в Dock",
            "保留在程序坞",
            "保留在 Dock",
        ),
        "dock.quit" => ("Quit", "Завершить", "退出", "結束"),
        "dock.empty_trash" => (
            "Empty Trash…",
            "Очистить Корзину…",
            "清倒废纸篓…",
            "清空垃圾桶…",
        ),
        "dock.run_on_dgpu" => (
            "Run on discrete GPU",
            "Запускать на видеокарте NVIDIA",
            "使用独立显卡运行",
            "使用獨立顯示卡執行",
        ),
        // --- Folder / file-manager windows ---
        "folder.name" => ("Name", "Имя", "名称", "名稱"),
        "folder.size" => ("Size", "Размер", "大小", "大小"),
        "folder.places" => ("Places", "Места", "位置", "位置"),
        "folder.devices" => ("Devices", "Устройства", "设备", "裝置"),
        "folder.filesystem" => ("File System", "Файловая система", "文件系统", "檔案系統"),
        "folder.open" => ("Open", "Открыть", "打开", "開啟"),
        "folder.open_in_new_window" => (
            "Open in New Window",
            "Открыть в новом окне",
            "在新窗口中打开",
            "在新視窗中開啟",
        ),
        "folder.rename" => ("Rename", "Переименовать", "重命名", "重新命名"),
        "folder.path_missing" => (
            "Path not found",
            "Путь не найден",
            "找不到路径",
            "找不到路徑",
        ),
        "folder.path_denied" => (
            "Access denied",
            "Нет доступа к папке",
            "没有文件夹访问权限",
            "沒有資料夾存取權限",
        ),
        "folder.retry_read" => (
            "{error} · F5 to retry",
            "{error} · F5 — повторить",
            "{error} · F5 重试",
            "{error} · F5 重試",
        ),
        "folder.partial_read" => (
            "Partial listing · {error} · F5 to retry",
            "Список неполный · {error} · F5 — повторить",
            "列表不完整 · {error} · F5 重试",
            "清單不完整 · {error} · F5 重試",
        ),
        "folder.renaming" => (
            "Renaming…",
            "Переименование…",
            "正在重命名…",
            "正在重新命名…",
        ),
        "folder.path_timeout" => (
            "The drive did not respond in time",
            "Диск не ответил вовремя",
            "磁盘响应超时",
            "磁碟回應逾時",
        ),
        "folder.path_failed" => (
            "Could not open this path",
            "Не удалось открыть путь",
            "无法打开此路径",
            "無法開啟此路徑",
        ),
        "folder.path_invalid" => (
            "Enter a local path",
            "Введите локальный путь",
            "请输入本地路径",
            "請輸入本機路徑",
        ),
        "folder.copy_path" => ("Copy Path", "Копировать путь", "复制路径", "複製路徑"),
        "folder.copy" => ("Copy", "Копировать", "复制", "複製"),
        "folder.cut" => ("Cut", "Вырезать", "剪切", "剪下"),
        "folder.move_to_trash" => ("Move to Trash", "В корзину", "移到废纸篓", "移到垃圾桶"),
        "folder.new_folder" => ("New Folder", "Новая папка", "新建文件夹", "新增資料夾"),
        "folder.new_text_file" => (
            "New Text File",
            "Новый текстовый файл",
            "新建文本文档",
            "新增文字檔案",
        ),
        "folder.paste" => ("Paste", "Вставить", "粘贴", "貼上"),
        "folder.open_terminal_here" => (
            "Open Terminal Here",
            "Открыть терминал здесь",
            "在此处打开终端",
            "在此開啟終端機",
        ),
        // --- Desktop context menu (shared wording with folder menu) ---
        "desktop.arrange" => ("Arrange", "Упорядочить", "整理", "整理"),
        "desktop.change_wallpaper" => (
            "Change Wallpaper…",
            "Изменить обои…",
            "更改墙纸…",
            "更改桌布…",
        ),
        // --- Search / Apps windows ---
        "panel.search" => ("Search", "Поиск", "搜索", "搜尋"),
        "panel.apps" => ("Apps", "Программы", "应用", "應用程式"),
        // --- Notifications / Do Not Disturb / lock screen ---
        "notify.notifications" => ("Notifications", "Уведомления", "通知", "通知"),
        "notify.do_not_disturb" => ("Do Not Disturb", "Не беспокоить", "勿扰模式", "勿擾模式"),
        "notify.settings" => (
            "Notification Settings…",
            "Настройки уведомлений…",
            "通知设置…",
            "通知設定…",
        ),
        "notify.clear" => ("Clear", "Очистить", "清除", "清除"),
        "lock.enter_password" => ("Enter password", "Введите пароль", "输入密码", "輸入密碼"),
        "lock.wrong_password" => ("Wrong password", "Неверный пароль", "密码错误", "密碼錯誤"),
        "lock.too_many_tries" => (
            "Too many attempts — wait and try again",
            "Слишком много попыток — подождите и попробуйте снова",
            "尝试次数过多，请稍后再试",
            "嘗試次數過多，請稍後再試",
        ),
        "lock.password_expired" => (
            "The password has expired — change it in a text console (Ctrl+Alt+F3)",
            "Срок действия пароля истёк — смените его в текстовой консоли (Ctrl+Alt+F3)",
            "密码已过期，请在文本控制台中修改（Ctrl+Alt+F3）",
            "密碼已過期，請在文字主控台中變更（Ctrl+Alt+F3）",
        ),
        "lock.account_expired" => (
            "The account has expired",
            "Срок действия учётной записи истёк",
            "账户已过期",
            "帳號已過期",
        ),
        "lock.check_failed" => (
            "The password could not be checked",
            "Не удалось проверить пароль",
            "无法验证密码",
            "無法驗證密碼",
        ),
        // --- v5: previously hardcoded Russian GUI strings ---
        "notify.crash_title" => (
            "Mimshel restarted after a crash",
            "Mimshel перезапустился после сбоя",
            "Mimshel 崩溃后已重启",
            "Mimshel 當機後已重新啟動",
        ),
        "notify.crash_details" => (
            "Details: mimshel crashes",
            "Подробности: mimshel crashes",
            "详情：mimshel crashes",
            "詳情：mimshel crashes",
        ),
        "crash.give_up_head" => (
            "Mimshel stopped — the service crashed 5 times in a row.",
            "Mimshel остановлен — служба падала 5 раз подряд.",
            "Mimshel 已停止——服务连续崩溃 5 次。",
            "Mimshel 已停止——服務連續當機 5 次。",
        ),
        "crash.give_up_reason" => (
            "Last reason:",
            "Последняя причина:",
            "最近原因：",
            "最近原因：",
        ),
        "crash.give_up_restore" => (
            "Restore the Xfce panel: mimshel restore",
            "Вернуть панель Xfce: mimshel restore",
            "恢复 Xfce 面板：mimshel restore",
            "還原 Xfce 面板：mimshel restore",
        ),
        "crash.kept_build" => (
            "The installed build crashes at its start, so the previous working build is running. Install a fixed build to return to it.",
            "Установленная сборка падает при запуске, поэтому работает прежняя рабочая. Поставьте исправленную сборку — она запустится сама.",
            "已安装的版本启动时崩溃，现在运行的是上一个可用版本。安装修复后的版本即可恢复。",
            "已安裝的版本啟動時當機，現在執行的是上一個可用版本。安裝修復後的版本即可恢復。",
        ),
        "dock.remove" => ("Remove", "Удалить", "移除", "移除"),
        "folder.search_placeholder" => (
            "Search in folder",
            "Поиск в папке",
            "在文件夹中搜索",
            "在資料夾中搜尋",
        ),
        "menubar.workspace" => ("Desktop", "Рабочий стол", "工作区", "工作區"),
        "menubar.sound_unnamed" => ("Unnamed", "Без названия", "未命名", "未命名"),
        "action.about_title" => (
            "About This Computer",
            "Об этом компьютере",
            "关于这台电脑",
            "關於這台電腦",
        ),
        "action.restart_title" => ("Restart", "Перезагрузить", "重启", "重新啟動"),
        "action.restart_text" => (
            "Do you really want to restart your computer?",
            "Вы действительно хотите перезагрузить компьютер?",
            "确实要重启计算机吗？",
            "確定要重新啟動電腦嗎？",
        ),
        "action.shutdown_title" => ("Shut Down", "Выключить", "关机", "關機"),
        "action.shutdown_text" => (
            "Do you really want to shut down your computer?",
            "Вы действительно хотите выключить компьютер?",
            "确实要关闭计算机吗？",
            "確定要關閉電腦嗎？",
        ),
        "action.logout_title" => ("Log Out", "Завершить сеанс", "退出登录", "登出"),
        "action.logout_text" => (
            "Close all programs and log out?",
            "Закрыть все программы и выйти из системы?",
            "关闭所有程序并退出登录吗？",
            "關閉所有程式並登出嗎？",
        ),
        "action.cancel" => ("Cancel", "Отменить", "取消", "取消"),
        // --- v6: desktop / wallpaper zenity + file-op errors missed by v5 ---
        "desktop.new_text_file_name" => (
            "New Document.txt",
            "Новый документ.txt",
            "新建文档.txt",
            "新增文件.txt",
        ),
        "desktop.launch_title" => (
            "Launch shortcut?",
            "Запустить ярлык?",
            "启动快捷方式？",
            "啟動捷徑？",
        ),
        "desktop.launch_ok" => ("Launch", "Запустить", "启动", "啟動"),
        "desktop.launch_text" => (
            "«{name}» is a program launcher, not a document.\nIt will run the command:\n\n<tt>{exec}</tt>\n\nOnly run it if you trust where it came from.",
            "«{name}» — ярлык программы, а не документ.\nОн выполнит команду:\n\n<tt>{exec}</tt>\n\nЗапускайте, только если доверяете тому, откуда он взялся.",
            "«{name}»是程序快捷方式，不是文档。\n它将执行命令：\n\n<tt>{exec}</tt>\n\n只有在信任其来源时才运行。",
            "«{name}»是程式捷徑，不是文件。\n它將執行指令：\n\n<tt>{exec}</tt>\n\n只有在信任其來源時才執行。",
        ),
        "desktop.error_title" => ("Desktop", "Рабочий стол", "桌面", "桌面"),
        "desktop.errors_more" => (
            "…and {n} more.",
            "…и ещё {n}.",
            "…以及另外 {n} 项。",
            "…以及另外 {n} 項。",
        ),
        "desktop.launcher_not_executable" => (
            "Launcher not marked executable: {e}",
            "Ярлык не помечен выполняемым: {e}",
            "快捷方式未标记为可执行：{e}",
            "捷徑未標記為可執行：{e}",
        ),
        "desktop.rename_invalid" => (
            "Invalid file name.",
            "Недопустимое имя файла.",
            "文件名无效。",
            "檔名無效。",
        ),
        "desktop.rename_no_dir" => ("No directory", "нет папки", "没有文件夹", "沒有資料夾"),
        "desktop.rename_exists" => (
            "«{new}» already exists in this folder.",
            "«{new}» уже есть в этой папке.",
            "“{new}”已存在于此文件夹中。",
            "「{new}」已存在於此資料夾中。",
        ),
        "desktop.disk_silent" => (
            "The disk does not answer.",
            "Диск не отвечает.",
            "磁盘没有响应。",
            "磁碟沒有回應。",
        ),
        "desktop.rename_check_failed" => (
            "Could not check destination name: {e}",
            "Не проверить имя назначения: {e}",
            "无法检查目标名称：{e}",
            "無法檢查目標名稱：{e}",
        ),
        "desktop.rename_failed" => (
            "Could not rename: {e}",
            "Не удалось переименовать: {e}",
            "重命名失败：{e}",
            "重新命名失敗：{e}",
        ),
        "desktop.rename_not_done" => (
            "Rename not completed: name is taken or file is unavailable.",
            "Переименование не выполнено: имя занято или файл недоступен.",
            "重命名未完成：名称已被占用或文件不可用。",
            "重新命名未完成：名稱已被佔用或檔案無法使用。",
        ),
        "transfer.title" => ("File Transfers", "Передача файлов", "文件传输", "檔案傳輸"),
        "transfer.copying" => (
            "Copying “{name}” to “{folder}”",
            "Копирование «{name}» в «{folder}»",
            "正在将“{name}”复制到“{folder}”",
            "正在將「{name}」拷貝到「{folder}」",
        ),
        "transfer.moving" => (
            "Moving “{name}” to “{folder}”",
            "Перемещение «{name}» в «{folder}»",
            "正在将“{name}”移动到“{folder}”",
            "正在將「{name}」移動到「{folder}」",
        ),
        "transfer.counting" => ("Counting…", "Подсчёт…", "正在统计…", "正在計算…"),
        "transfer.removing" => (
            "Removing originals…",
            "Удаление исходных…",
            "正在删除原文件…",
            "正在刪除原始檔案…",
        ),
        "transfer.finishing" => ("Finishing…", "Завершение…", "正在完成…", "正在完成…"),
        "transfer.stopping" => ("Stopping…", "Остановка…", "正在停止…", "正在停止…"),
        "transfer.measuring" => (
            "Measuring progress…",
            "Измерение прогресса…",
            "正在测量进度…",
            "正在測量進度…",
        ),
        "transfer.stop" => ("Stop", "Остановить", "停止", "停止"),
        "transfer.amount" => (
            "{done} of {total}",
            "{done} из {total}",
            "{done} / {total}",
            "{done} / {total}",
        ),
        "transfer.remaining" => (
            " — about {minutes} min remaining",
            " — осталось около {minutes} мин",
            " — 预计剩余 {minutes} 分钟",
            " — 預估剩餘 {minutes} 分鐘",
        ),
        "transfer.bytes" => ("B", "Б", "字节", "位元組"),
        "transfer.kb" => ("KB", "КБ", "KB", "KB"),
        "transfer.mb" => ("MB", "МБ", "MB", "MB"),
        "transfer.gb" => ("GB", "ГБ", "GB", "GB"),
        "transfer.tb" => ("TB", "ТБ", "TB", "TB"),
        // What happened first: a long disk name is cut off at the end.
        "disk.readonly_title" => (
            "Read-only: “{name}”",
            "Только чтение: «{name}»",
            "只读：“{name}”",
            "唯讀：「{name}」",
        ),
        // A banner shows two body lines; Chinese breaks only at newlines.
        "disk.readonly_windows" => (
            "Not ejected properly. To write again, check it in Windows: Properties → Tools.",
            "Не извлечён правильно — проверьте в Windows: «Свойства» → «Сервис».",
            "磁盘未正确弹出，需要检查。\n请在 Windows 中：属性 → 工具 → 检查。",
            "磁碟未正確退出，需要檢查。\n請在 Windows 中：內容 → 工具 → 檢查。",
        ),
        "disk.readonly_other" => (
            "Writing to it could not be turned on; it may have errors. Its files can be copied.",
            "Запись не включилась — возможно, на диске ошибки. Файлы читаются.",
            "无法开启写入，可能有错误。\n其中的文件仍可复制。",
            "無法開啟寫入，可能有錯誤。\n其中的檔案仍可拷貝。",
        ),
        "disk.failed_title" => (
            "Could not connect “{name}”",
            "Не удалось подключить «{name}»",
            "无法连接“{name}”",
            "無法連接「{name}」",
        ),
        "desktop.transfer_exists" => (
            "Destination file {dest} already exists.",
            "Файл назначения {dest} уже существует.",
            "目标文件 {dest} 已存在。",
            "目標檔案 {dest} 已存在。",
        ),
        "desktop.transfer_check_failed" => (
            "Could not check {dest}: {e}",
            "Не проверить {dest}: {e}",
            "无法检查 {dest}：{e}",
            "無法檢查 {dest}：{e}",
        ),
        "desktop.transfer_read_failed" => (
            "Could not read {src}: {e}",
            "Не прочитать {src}: {e}",
            "无法读取 {src}：{e}",
            "無法讀取 {src}：{e}",
        ),
        "desktop.transfer_partial" => (
            "Transfer incomplete. Check {dest} before retrying.",
            "Передача не завершена. Проверьте {dest} перед повторной попыткой.",
            "传输未完成。请在重试前检查 {dest}。",
            "傳輸未完成。請在重試前檢查 {dest}。",
        ),
        "desktop.transfer_failed" => (
            "Could not move «{name}»: destination is taken or unavailable.",
            "Не удалось перенести «{name}»: файл назначения занят или недоступен.",
            "无法移动“{name}”：目标已被占用或不可用。",
            "無法移動「{name}」：目標已被佔用或無法使用。",
        ),
        "wallpaper.pick_title" => (
            "Choose a picture for wallpaper",
            "Картинка для обоев",
            "为墙纸选择图片",
            "為桌布選擇圖片",
        ),
        "wallpaper.pick_filter" => ("Pictures", "Картинки", "图片", "圖片"),
        // --- Generic file counts (folder status bar uses these words) ---
        // Note: the status bar still formats counts in code; these are the
        // nouns it should use. Full plural rules are a TODO (see docs/i18n.md).
        "status.folders" => ("folders", "папки", "个文件夹", "個資料夾"),
        "status.files" => ("files", "файла", "个文件", "個檔案"),
        "status.free" => ("Free", "Свободно", "可用", "可用"),
        // --- System Settings window (crates/settings) ---
        "settings.title" => (
            "System Settings",
            "Системные настройки",
            "系统设置",
            "系統設定",
        ),
        "settings.group.system" => ("System", "Система", "系统", "系統"),
        "settings.appearance" => ("Appearance", "Оформление", "外观", "外觀"),
        "settings.wallpaper" => ("Wallpaper", "Обои", "墙纸", "桌布"),
        "settings.menubar" => ("Menu Bar", "Строка меню", "菜单栏", "選單列"),
        "settings.dock" => ("Dock", "Док", "程序坞", "Dock"),
        "settings.lock" => ("Lock Screen", "Экран блокировки", "锁定屏幕", "鎖定畫面"),
        "settings.apps" => ("Apps", "Программы", "应用", "應用程式"),
        "settings.terminal" => ("Terminal", "Терминал", "终端", "終端機"),
        "settings.parts" => ("Components", "Компоненты", "组件", "元件"),
        "settings.health" => ("Status", "Диагностика", "状态", "狀態"),
        "settings.health_checking" => ("Checking…", "Проверяю…", "正在检查…", "正在檢查…"),
        "settings.health_ok" => (
            "Everything is in place",
            "Всё на месте",
            "一切正常",
            "一切正常",
        ),
        "settings.health_passed" => (
            "Checks passed: {n}",
            "Проверок пройдено: {n}",
            "已通过检查：{n}",
            "已通過檢查：{n}",
        ),
        "settings.health_failed" => (
            "Needs attention: {n} of {total} checks",
            "Требуют внимания: {n} из {total} проверок",
            "需要处理：{total} 项检查中的 {n} 项",
            "需要處理：{total} 項檢查中的 {n} 項",
        ),
        "settings.health_check" => ("Check again", "Проверить снова", "重新检查", "重新檢查"),
        "settings.health_problems" => ("Problems: {n}", "Проблем: {n}", "问题：{n}", "問題：{n}"),
        "settings.health_fix_label" => (
            "Fix what Mimshel can fix itself",
            "Починить то, что Mimshel может сам",
            "修复 Mimshel 能自行修复的问题",
            "修復 Mimshel 能自行修復的問題",
        ),
        "settings.health_fix_hint" => (
            "The parts above are applied again; Mimshel restarts",
            "Эти части применяются заново; Mimshel перезапустится",
            "将重新应用上述部分；Mimshel 会重新启动",
            "將重新套用上述部分；Mimshel 會重新啟動",
        ),
        "settings.health_fix" => ("Fix", "Починить", "修复", "修復"),
        "settings.health_part_env" => (
            "Graphical session",
            "Графический сеанс",
            "图形会话",
            "圖形工作階段",
        ),
        "settings.health_part_install" => (
            "Packages, themes and fonts",
            "Пакеты, темы и шрифты",
            "软件包、主题和字体",
            "套件、主題和字型",
        ),
        "settings.health_part_notify" => ("Notifications", "Уведомления", "通知", "通知"),
        "settings.health_part_desktop" => ("Desktop", "Рабочий стол", "桌面", "桌面"),
        "settings.health_part_folders" => ("File manager", "Проводник", "文件管理器", "檔案管理員"),
        "settings.health_part_menu" => (
            "Main menu and shortcuts",
            "Главное меню и сочетания клавиш",
            "主菜单和快捷键",
            "主選單和快速鍵",
        ),
        "settings.health_part_service" => (
            "Mimshel service",
            "Служба Mimshel",
            "Mimshel 服务",
            "Mimshel 服務",
        ),
        "settings.health_part_config" => ("Settings file", "Файл настроек", "设置文件", "設定檔"),
        "settings.health_part_build" => (
            "Installed build",
            "Установленная сборка",
            "已安装的版本",
            "已安裝的版本",
        ),
        "settings.health_advice_install" => (
            "Run ./install.sh in the project folder",
            "Запустите ./install.sh в папке проекта",
            "请在项目文件夹中运行 ./install.sh",
            "請在專案資料夾中執行 ./install.sh",
        ),
        "settings.health_advice_config" => (
            "There is a mistake in the settings file: correct it by hand",
            "В файле настроек ошибка: исправьте её вручную",
            "设置文件有错误：请手动修正",
            "設定檔有錯誤：請手動修正",
        ),
        "settings.health_advice_build" => (
            "It crashes at its start: install a fixed build",
            "Она падает при запуске: поставьте исправленную сборку",
            "它在启动时崩溃：请安装修复后的版本",
            "它在啟動時當機：請安裝修復後的版本",
        ),
        "settings.displays" => ("Displays", "Мониторы", "显示器", "顯示器"),
        "settings.keyboard" => ("Keyboard", "Клавиатура", "键盘", "鍵盤"),
        "settings.mouse" => (
            "Mouse & Touchpad",
            "Мышь и тачпад",
            "鼠标与触控板",
            "滑鼠與觸控板",
        ),
        "settings.sound" => ("Sound", "Звук", "声音", "聲音"),
        "settings.network" => ("Network", "Сеть", "网络", "網路"),
        "settings.power" => ("Power", "Питание", "电源", "電源"),
        "settings.bluetooth" => ("Bluetooth", "Bluetooth", "蓝牙", "藍牙"),
        "settings.xfce" => (
            "All Xfce Settings",
            "Все настройки Xfce",
            "所有 Xfce 设置",
            "所有 Xfce 設定",
        ),
        "settings.link_text" => (
            "These settings open in a separate window.",
            "Эти настройки открываются в отдельном окне.",
            "这些设置在单独的窗口中打开。",
            "這些設定會在獨立視窗中開啟。",
        ),
        "settings.open" => ("Open", "Открыть", "打开", "開啟"),
        "settings.appearance_mode" => ("Shell theme", "Тема оболочки", "外壳主题", "介面主題"),
        "settings.accent" => ("Accent color", "Цвет акцента", "强调色", "強調色"),
        "settings.dark" => ("Dark", "Тёмная", "深色", "深色"),
        "settings.light" => ("Light", "Светлая", "浅色", "淺色"),
        "settings.blue" => ("Blue", "Синий", "蓝色", "藍色"),
        "settings.teal" => ("Teal", "Бирюзовый", "青色", "青色"),
        "settings.violet" => ("Violet", "Фиолетовый", "紫色", "紫色"),
        "settings.amber" => ("Amber", "Янтарный", "琥珀色", "琥珀色"),
        "settings.density" => (
            "Interface density",
            "Плотность строк",
            "界面密度",
            "介面密度",
        ),
        "settings.compact" => ("Compact", "Компактная", "紧凑", "緊湊"),
        "settings.regular" => ("Regular", "Обычная", "标准", "標準"),
        "settings.motion" => ("Animations", "Анимации", "动画", "動畫"),
        "settings.find" => ("Search settings", "Найти настройку", "搜索设置", "搜尋設定"),
        "settings.no_matches" => ("No matches", "Ничего не найдено", "没有结果", "沒有結果"),
        "settings.startup" => ("Autostart", "Автозагрузка", "自动启动", "自動啟動"),
        "settings.shortcuts" => ("Keyboard shortcuts", "Сочетания клавиш", "快捷键", "快速鍵"),
        "settings.hardware" => ("Hardware", "Оборудование", "硬件", "硬體"),
        "folder.pinned" => ("Pinned", "Закреплено", "已固定", "已釘選"),
        "folder.preview" => ("Quick Look", "Быстрый просмотр", "快速预览", "快速預覽"),
        "folder.no_preview" => (
            "Preview unavailable",
            "Нет предпросмотра",
            "无法预览",
            "無法預覽",
        ),
        "folder.pin" => ("Pin folder", "Закрепить папку", "固定文件夹", "釘選資料夾"),
        "folder.unpin" => ("Unpin folder", "Открепить папку", "取消固定", "取消釘選"),
        "folder.undo" => (
            "Undo rename",
            "Отменить переименование",
            "撤销重命名",
            "復原重新命名",
        ),
        "folder.new_tab" => ("New tab", "Новая вкладка", "新标签页", "新增分頁"),
        "folder.create_failed" => (
            "Could not create the file or folder.",
            "Не удалось создать файл или папку.",
            "无法创建文件或文件夹。",
            "無法建立檔案或資料夾。",
        ),
        "folder.undo_changed" => (
            "The file has changed. Rename was not undone.",
            "Файл изменился. Вернуть имя не удалось.",
            "文件已更改，无法撤销重命名。",
            "檔案已變更，無法復原重新命名。",
        ),
        "folder.pin_failed" => (
            "Could not update pinned folders.",
            "Не удалось обновить закреплённые папки.",
            "无法更新固定文件夹。",
            "無法更新釘選資料夾。",
        ),
        "settings.devices" => (
            "Devices & power",
            "Устройства и питание",
            "设备与电源",
            "裝置與電源",
        ),
        "settings.output" => ("Audio output", "Вывод звука", "音频输出", "音訊輸出"),
        "settings.input" => ("Microphone", "Микрофон", "麦克风", "麥克風"),
        "settings.profile" => ("Power profile", "Профиль питания", "电源模式", "電源模式"),
        "settings.power-saver" => ("Power saver", "Энергосбережение", "节能", "節能"),
        "settings.balanced" => ("Balanced", "Сбалансированный", "平衡", "平衡"),
        "settings.performance" => ("Performance", "Производительность", "高性能", "高效能"),
        "settings.cpu" => ("CPU", "Процессор", "处理器", "處理器"),
        "settings.gpu" => ("Graphics", "Видеокарта", "显卡", "顯示卡"),
        "settings.memory" => ("Memory", "Оперативная память", "内存", "記憶體"),
        "settings.refresh_devices" => ("Refresh", "Обновить", "刷新", "重新整理"),
        "settings.device_failed" => (
            "Device or profile unavailable",
            "Устройство или профиль недоступны",
            "设备或模式不可用",
            "裝置或模式無法使用",
        ),
        "settings.pause_video" => (
            "Pause video wallpaper",
            "Пауза видеообоев",
            "暂停视频壁纸",
            "暫停影片桌布",
        ),
        "settings.snap" => (
            "Tile windows with Super",
            "Размещать окна через Super",
            "使用 Super 平铺窗口",
            "使用 Super 平鋪視窗",
        ),
        "settings.snap_hint" => (
            "Arrows for halves, Home, End, PgUp, PgDn for corners. Free keys only.",
            "Стрелки для половин, Home, End, PgUp, PgDn для углов. Только свободные клавиши.",
            "方向键分半，Home、End、PgUp、PgDn 分角。仅限未分配的按键。",
            "方向鍵分半，Home、End、PgUp、PgDn 分角。僅限未指派的按鍵。",
        ),
        "settings.snap_failed" => (
            "No free bindings or Xfce settings unavailable",
            "Нет свободных сочетаний или Xfce недоступен",
            "没有可用快捷键或 Xfce 设置不可用",
            "沒有可用快速鍵或 Xfce 設定無法使用",
        ),
        "settings.workspaces" => (
            "Switch workspaces",
            "Переключать рабочие столы",
            "切换工作区",
            "切換工作區",
        ),
        "settings.group.external" => (
            "Separate windows",
            "В отдельных окнах",
            "独立窗口",
            "獨立視窗",
        ),
        "settings.group.locale" => (
            "Language and scale",
            "Язык и масштаб",
            "语言和缩放",
            "語言和縮放",
        ),
        "settings.group.programs" => (
            "Application windows",
            "Оформление приложений",
            "应用窗口",
            "應用程式視窗",
        ),
        "settings.group.input" => (
            "Sound and power",
            "Звук и питание",
            "声音和电源",
            "聲音與電源",
        ),
        "settings.effects" => ("Motion", "Эффекты", "动效", "動態效果"),
        "settings.autosave" => (
            "Changes apply automatically",
            "Изменения применяются сразу",
            "更改自动生效",
            "變更自動生效",
        ),
        "settings.video_help" => (
            "While a game or app is in full screen.",
            "Когда игра или приложение занимает весь экран.",
            "当游戏或应用全屏运行时。",
            "當遊戲或應用程式以全螢幕執行時。",
        ),
        "settings.dock_hint" => (
            "Move the pointer to the bottom edge to bring the Dock back.",
            "Подведите курсор к нижнему краю экрана, чтобы вернуть док.",
            "将指针移到屏幕底部可显示程序坞。",
            "將游標移到螢幕底部可顯示 Dock。",
        ),
        "settings.term_hint" => (
            "Used when a program asks to open a terminal.",
            "Запускается, когда программе нужен терминал.",
            "程序请求打开终端时使用。",
            "程式要求開啟終端機時使用。",
        ),
        "settings.edit_hint" => (
            "Enter to save · Esc to cancel",
            "Enter — сохранить, Esc — отменить",
            "Enter 保存 · Esc 取消",
            "Enter 儲存 · Esc 取消",
        ),
        "settings.no_results_hint" => (
            "Try a shorter search",
            "Попробуйте другое слово",
            "请更换搜索词",
            "請更換搜尋詞",
        ),
        "settings.pixels" => ("px", "px", "像素", "像素"),
        "settings.language" => ("Language", "Язык", "语言", "語言"),
        "settings.language_auto" => (
            "Same as the system",
            "Как в системе",
            "跟随系统",
            "跟隨系統",
        ),
        "settings.scale" => ("Scale", "Масштаб", "缩放", "縮放"),
        "settings.scale_auto" => ("Automatic", "Автоматически", "自动", "自動"),
        "settings.gtk_theme" => ("Window theme", "Тема окон", "窗口主题", "視窗主題"),
        "settings.icon_theme" => ("Icons", "Значки", "图标", "圖示"),
        "settings.cursor_theme" => ("Pointer", "Курсор", "指针", "指標"),
        "settings.font" => ("Font", "Шрифт", "字体", "字型"),
        "settings.png_icons" => (
            "Ready-made PNG icons for GTK apps",
            "Готовые PNG-значки для программ GTK",
            "为 GTK 应用使用预渲染的 PNG 图标",
            "為 GTK 應用程式使用預先算繪的 PNG 圖示",
        ),
        "settings.png_icons_hint" => (
            "Opens windows faster. Uses about 26 MB.",
            "Ускоряет открытие окон. Занимает около 26 МБ.",
            "窗口打开更快。约占 26 MB。",
            "視窗開啟更快。約佔 26 MB。",
        ),
        "settings.wallpaper_space" => ("Space", "Космос", "星空", "星空"),
        "settings.wallpaper_waves" => ("Waves", "Волны", "波浪", "波浪"),
        "settings.wallpaper_aurora" => ("Aurora", "Сияние", "极光", "極光"),
        "settings.wallpaper_picture" => ("Your picture", "Своя картинка", "自选图片", "自選圖片"),
        "settings.wallpaper_pick" => (
            "Choose a Picture…",
            "Выбрать картинку…",
            "选取图片…",
            "選擇圖片…",
        ),
        "settings.menubar_height" => ("Height", "Высота панели", "高度", "高度"),
        "settings.clock_format" => ("Clock", "Часы", "时钟", "時鐘"),
        "settings.menu_icon" => ("Menu icon", "Значок меню", "菜单图标", "選單圖示"),
        "settings.menu_icon_hint" => (
            "mimshel-logo is our planet; or an icon name from the theme, or a file path.",
            "Укажите имя значка или путь к файлу. Для логотипа Mimshel введите mimshel-logo.",
            "mimshel-logo 是我们的行星；也可以填主题中的图标名或文件路径。",
            "mimshel-logo 是我們的行星；也可以填主題中的圖示名稱或檔案路徑。",
        ),
        "settings.icon_size" => ("Icon size", "Размер значков", "图标大小", "圖示大小"),
        "settings.magnify" => (
            "Magnify icons under the pointer",
            "Увеличивать значки под указателем",
            "放大指针下的图标",
            "放大指標下的圖示",
        ),
        "settings.magnify_amount" => ("Magnification", "Увеличение", "放大倍率", "放大倍率"),
        "settings.dock_hide" => ("Hide the Dock", "Прятать док", "隐藏程序坞", "隱藏 Dock"),
        "settings.hide_never" => ("Never", "Никогда", "从不", "永不"),
        "settings.hide_smart" => (
            "When a window covers it",
            "Когда окно перекрывает док",
            "当窗口遮挡时",
            "當視窗遮住時",
        ),
        "settings.hide_auto" => ("Always", "Всегда", "始终", "一律"),
        "settings.hide_maximized" => (
            "When a window is maximized",
            "Когда окно развёрнуто",
            "当窗口最大化时",
            "當視窗最大化時",
        ),
        "settings.lock_after" => (
            "Lock after inactivity",
            "Блокировать после бездействия",
            "闲置后锁定",
            "閒置後鎖定",
        ),
        "settings.screen_off" => (
            "Turn the screen off after locking",
            "Гасить экран после блокировки",
            "锁定后关闭屏幕",
            "鎖定後關閉螢幕",
        ),
        "settings.minutes" => ("{n} min", "{n} мин", "{n} 分钟", "{n} 分鐘"),
        "settings.placeholder" => (
            "Password field hint",
            "Подсказка в поле пароля",
            "密码栏提示",
            "密碼欄提示",
        ),
        "settings.apps_window" => (
            "Apps window",
            "Окно «Программы»",
            "“应用”窗口",
            "「應用程式」視窗",
        ),
        "settings.columns" => ("Columns", "Столбцов", "列数", "欄數"),
        "settings.rows" => ("Rows", "Строк", "行数", "列數"),
        "settings.terminal_command" => (
            "Terminal for apps that need one",
            "Команда запуска",
            "需要终端的应用所用的终端",
            "需要終端機的應用程式所用的終端機",
        ),
        "settings.osc52" => (
            "Programs may set the clipboard (OSC 52)",
            "Разрешить программам запись в буфер обмена (OSC 52)",
            "允许程序设置剪贴板（OSC 52）",
            "允許程式設定剪貼簿（OSC 52）",
        ),
        "settings.parts_hint" => (
            "Turn one off to bring back the program Xfce had.",
            "Выключите — вернётся прежняя программа Xfce.",
            "关闭后将恢复 Xfce 原来的程序。",
            "關閉後將恢復 Xfce 原本的程式。",
        ),
        "settings.part_dock" => (
            "Dock (otherwise Plank)",
            "Док (иначе Plank)",
            "程序坞（否则用 Plank）",
            "Dock（否則用 Plank）",
        ),
        "settings.part_menubar" => (
            "Menu bar (otherwise the Xfce panel)",
            "Строка меню (иначе панель Xfce)",
            "菜单栏（否则用 Xfce 面板）",
            "選單列（否則用 Xfce 面板）",
        ),
        "settings.part_notify" => (
            "Notifications (otherwise xfce4-notifyd)",
            "Уведомления (иначе xfce4-notifyd)",
            "通知（否则用 xfce4-notifyd）",
            "通知（否則用 xfce4-notifyd）",
        ),
        "settings.part_desktop" => (
            "Desktop (otherwise xfdesktop)",
            "Рабочий стол (иначе xfdesktop)",
            "桌面（否则用 xfdesktop）",
            "桌面（否則用 xfdesktop）",
        ),
        "settings.part_folders" => (
            "Folder windows (otherwise Thunar)",
            "Окна папок (иначе Thunar)",
            "文件夹窗口（否则用 Thunar）",
            "資料夾視窗（否則用 Thunar）",
        ),
        "settings.part_search" => (
            "Search (otherwise rofi)",
            "Поиск (иначе rofi)",
            "搜索（否则用 rofi）",
            "搜尋（否則用 rofi）",
        ),
        "settings.part_apps" => (
            "Apps window (otherwise rofi)",
            "Окно «Программы» (иначе rofi)",
            "“应用”窗口（否则用 rofi）",
            "「應用程式」視窗（否則用 rofi）",
        ),
        "settings.applying" => ("Applying…", "Применяется…", "正在应用…", "正在套用…"),
        "settings.restarting" => (
            "Applying — Mimshel restarts for this…",
            "Применяется — Mimshel перезапускается…",
            "正在应用 — Mimshel 正在重新启动…",
            "正在套用 — Mimshel 正在重新啟動…",
        ),
        "settings.applied" => ("Applied", "Применено", "已应用", "已套用"),
        "settings.failed" => (
            "Could not apply: {e}",
            "Не удалось применить: {e}",
            "无法应用：{e}",
            "無法套用：{e}",
        ),
        "settings.resolution" => ("Resolution", "Разрешение", "分辨率", "解析度"),
        "settings.refresh" => ("Refresh rate", "Частота обновления", "刷新率", "更新頻率"),
        "settings.hz" => ("{n} Hz", "{n} Гц", "{n} Hz", "{n} Hz"),
        "settings.recommended" => ("(recommended)", "(рекомендуется)", "（推荐）", "（建議）"),
        "settings.rotation" => ("Rotation", "Поворот", "旋转", "旋轉"),
        "settings.rot_normal" => ("Standard", "Обычный", "标准", "標準"),
        "settings.rot_left" => ("90° left", "90° влево", "向左 90°", "向左 90°"),
        "settings.rot_right" => ("90° right", "90° вправо", "向右 90°", "向右 90°"),
        "settings.rot_inverted" => ("180°", "180°", "180°", "180°"),
        "settings.display_on" => ("On", "Включён", "开启", "開啟"),
        "settings.display_primary" => (
            "Main display (menu bar and Dock)",
            "Основной (строка меню и док)",
            "主显示器（菜单栏和程序坞）",
            "主顯示器（選單列與 Dock）",
        ),
        "settings.arrangement" => ("Position", "Расположение", "位置", "位置"),
        "settings.side_right" => (
            "Right of {name}",
            "Справа от «{name}»",
            "在“{name}”右侧",
            "在「{name}」右側",
        ),
        "settings.side_left" => (
            "Left of {name}",
            "Слева от «{name}»",
            "在“{name}”左侧",
            "在「{name}」左側",
        ),
        "settings.side_above" => (
            "Above {name}",
            "Над «{name}»",
            "在“{name}”上方",
            "在「{name}」上方",
        ),
        "settings.side_below" => (
            "Below {name}",
            "Под «{name}»",
            "在“{name}”下方",
            "在「{name}」下方",
        ),
        "settings.side_mirror" => (
            "Mirror {name}",
            "Как «{name}» (зеркало)",
            "镜像“{name}”",
            "鏡像「{name}」",
        ),
        "settings.keep_title" => (
            "Keep these display settings?",
            "Оставить эти настройки мониторов?",
            "保留这些显示器设置吗？",
            "要保留這些顯示器設定嗎？",
        ),
        "settings.keep_text" => (
            "The old ones come back in {n} s.",
            "Прежние вернутся через {n} с.",
            "{n} 秒后恢复原设置。",
            "{n} 秒後恢復原設定。",
        ),
        "settings.keep" => ("Keep", "Оставить", "保留", "保留"),
        "settings.revert" => ("Revert", "Вернуть", "还原", "還原"),
        "settings.layouts" => ("Input sources", "Раскладки", "输入法", "輸入方式"),
        "settings.remove" => ("Remove", "Убрать", "移除", "移除"),
        "settings.add_layout" => (
            "Add a layout",
            "Добавить раскладку",
            "添加键盘布局",
            "加入鍵盤配置",
        ),
        "settings.choose" => ("Choose…", "Выбрать…", "选择…", "選擇…"),
        "settings.layout_switch" => (
            "Switch layouts with",
            "Переключение раскладки",
            "切换布局",
            "切換配置",
        ),
        "settings.switch_none" => ("None", "Нет", "无", "無"),
        "settings.repeat_delay" => (
            "Delay until repeat, ms",
            "Задержка до повтора, мс",
            "重复前延迟（毫秒）",
            "重複前延遲（毫秒）",
        ),
        "settings.repeat_rate" => (
            "Key repeat, per second",
            "Повтор клавиш, в секунду",
            "按键重复（每秒）",
            "按鍵重複（每秒）",
        ),
        "settings.numlock" => (
            "Num Lock on at login",
            "Num Lock включён при входе",
            "登录时开启 Num Lock",
            "登入時開啟 Num Lock",
        ),
        "settings.space" => ("Space", "Пробел", "空格", "空白鍵"),
        // The checks of `mimshel doctor` have a table of their own.
        _ => match crate::doctor_texts::texts(key) {
            Some(texts) => texts,
            None => return key,
        },
    };
    match lang {
        Language::En => en,
        Language::Ru => ru,
        Language::Zh => zh,
        Language::ZhTw => zh_tw,
        Language::Auto => en, // unreachable: resolve() already handled Auto
    }
}

/// All keys in [`t`] (used by tests: every key must have all 3 languages).
pub const KEYS: &[&str] = &[
    "transfer.finishing",
    "transfer.title",
    "transfer.copying",
    "transfer.moving",
    "transfer.counting",
    "transfer.removing",
    "transfer.stopping",
    "transfer.measuring",
    "transfer.stop",
    "transfer.amount",
    "transfer.remaining",
    "transfer.bytes",
    "transfer.kb",
    "transfer.mb",
    "transfer.gb",
    "transfer.tb",
    "disk.readonly_title",
    "disk.readonly_windows",
    "disk.readonly_other",
    "disk.failed_title",
    "app.terminal",
    "app.file_manager",
    "app.xfce_terminal",
    "app.text_editor",
    "app.settings",
    "app.task_manager",
    "app.home",
    "menu.shell",
    "menu.edit",
    "menu.view",
    "menu.window",
    "term.new_window",
    "term.new_tab",
    "term.close_tab",
    "term.close_window",
    "term.copy",
    "term.paste",
    "term.select_all",
    "term.clear_history",
    "term.zoom_in",
    "term.zoom_out",
    "term.zoom_reset",
    "term.next_tab",
    "term.prev_tab",
    "dock.trash",
    "dock.open",
    "dock.new_window",
    "dock.keep_in_dock",
    "dock.quit",
    "dock.empty_trash",
    "dock.run_on_dgpu",
    "folder.name",
    "folder.size",
    "folder.places",
    "folder.devices",
    "folder.filesystem",
    "folder.open",
    "folder.open_in_new_window",
    "folder.rename",
    "folder.copy",
    "folder.path_missing",
    "folder.path_denied",
    "folder.retry_read",
    "folder.partial_read",
    "folder.renaming",
    "folder.path_timeout",
    "folder.path_failed",
    "folder.path_invalid",
    "folder.copy_path",
    "folder.cut",
    "folder.move_to_trash",
    "folder.new_folder",
    "folder.new_text_file",
    "folder.paste",
    "folder.open_terminal_here",
    "desktop.arrange",
    "desktop.change_wallpaper",
    "panel.search",
    "panel.apps",
    "notify.notifications",
    "notify.do_not_disturb",
    "notify.settings",
    "notify.clear",
    "lock.enter_password",
    "lock.wrong_password",
    "lock.too_many_tries",
    "lock.password_expired",
    "lock.account_expired",
    "lock.check_failed",
    "notify.crash_title",
    "notify.crash_details",
    "crash.give_up_head",
    "crash.give_up_reason",
    "crash.give_up_restore",
    "crash.kept_build",
    "dock.remove",
    "folder.search_placeholder",
    "menubar.workspace",
    "menubar.sound_unnamed",
    "action.about_title",
    "action.restart_title",
    "action.restart_text",
    "action.shutdown_title",
    "action.shutdown_text",
    "action.logout_title",
    "action.logout_text",
    "action.cancel",
    "desktop.new_text_file_name",
    "desktop.launch_title",
    "desktop.launch_ok",
    "desktop.launch_text",
    "desktop.error_title",
    "desktop.errors_more",
    "desktop.launcher_not_executable",
    "desktop.rename_invalid",
    "desktop.rename_no_dir",
    "desktop.rename_exists",
    "desktop.disk_silent",
    "desktop.rename_check_failed",
    "desktop.rename_failed",
    "desktop.rename_not_done",
    "desktop.transfer_exists",
    "desktop.transfer_check_failed",
    "desktop.transfer_read_failed",
    "desktop.transfer_failed",
    "desktop.transfer_partial",
    "wallpaper.pick_title",
    "wallpaper.pick_filter",
    "status.folders",
    "status.files",
    "status.free",
    "apple.about",
    "apple.settings",
    "apple.forcequit",
    "apple.sleep",
    "apple.restart",
    "apple.shutdown",
    "apple.lock",
    "apple.logout",
    "menu.minimize",
    "control.network",
    "control.on",
    "control.off",
    "control.not_connected",
    "control.unavailable",
    "control.dnd1",
    "control.dnd2",
    "control.display",
    "control.sound",
    "osd.brightness",
    "osd.muted",
    "control.hidden_icons",
    "net.network",
    "net.wired",
    "net.wifi_networks",
    "net.searching",
    "net.no_networks",
    "net.wifi_off",
    "net.no_devices",
    "net.cable_unplugged",
    "net.connected",
    "net.connecting",
    "net.settings",
    "bt.my_devices",
    "bt.other_devices",
    "bt.searching",
    "bt.no_devices",
    "bt.off",
    "bt.disconnecting",
    "bt.connecting",
    "bt.pairing",
    "bt.connected",
    "bt.settings",
    "sound.title",
    "sound.off",
    "sound.apps",
    "sound.output",
    "sound.settings",
    "battery.title",
    "battery.fully_charged",
    "battery.charging_full",
    "battery.charging",
    "battery.on_battery_left",
    "battery.on_battery",
    "battery.plugged_not_charging",
    "battery.empty",
    "battery.unknown",
    "battery.time_hour",
    "battery.time_min",
    "battery.less_than_minute",
    "battery.power_settings",
    "panel.nothing_found",
    "wallpaper.title",
    "wallpaper.custom",
    "wallpaper.pick",
    "wallpaper.space",
    "wallpaper.waves",
    "wallpaper.aurora",
    "about.computer",
    "about.processor",
    "about.memory",
    "about.graphics",
    "about.disk",
    "about.shell",
    "about.screen",
    "about.kernel",
    "settings.title",
    "settings.group.system",
    "settings.appearance",
    "settings.wallpaper",
    "settings.menubar",
    "settings.dock",
    "settings.lock",
    "settings.apps",
    "settings.terminal",
    "settings.parts",
    "settings.health",
    "settings.health_checking",
    "settings.health_ok",
    "settings.health_passed",
    "settings.health_failed",
    "settings.health_check",
    "settings.health_problems",
    "settings.health_fix_label",
    "settings.health_fix_hint",
    "settings.health_fix",
    "settings.health_part_env",
    "settings.health_part_install",
    "settings.health_part_notify",
    "settings.health_part_desktop",
    "settings.health_part_folders",
    "settings.health_part_menu",
    "settings.health_part_service",
    "settings.health_part_config",
    "settings.health_part_build",
    "settings.health_advice_install",
    "settings.health_advice_config",
    "settings.health_advice_build",
    "settings.displays",
    "settings.keyboard",
    "settings.mouse",
    "settings.sound",
    "settings.network",
    "settings.power",
    "settings.bluetooth",
    "settings.xfce",
    "settings.link_text",
    "settings.open",
    "settings.appearance_mode",
    "settings.accent",
    "settings.dark",
    "settings.light",
    "settings.blue",
    "settings.teal",
    "settings.violet",
    "settings.amber",
    "settings.density",
    "settings.compact",
    "settings.regular",
    "settings.motion",
    "settings.find",
    "settings.no_matches",
    "settings.startup",
    "settings.shortcuts",
    "settings.hardware",
    "folder.pinned",
    "folder.preview",
    "folder.no_preview",
    "folder.pin",
    "folder.unpin",
    "folder.undo",
    "folder.new_tab",
    "folder.create_failed",
    "folder.undo_changed",
    "folder.pin_failed",
    "settings.devices",
    "settings.output",
    "settings.input",
    "settings.profile",
    "settings.power-saver",
    "settings.balanced",
    "settings.performance",
    "settings.cpu",
    "settings.gpu",
    "settings.memory",
    "settings.refresh_devices",
    "settings.device_failed",
    "settings.pause_video",
    "settings.snap",
    "settings.snap_hint",
    "settings.snap_failed",
    "settings.workspaces",
    "settings.group.external",
    "settings.group.locale",
    "settings.group.programs",
    "settings.group.input",
    "settings.effects",
    "settings.autosave",
    "settings.video_help",
    "settings.dock_hint",
    "settings.term_hint",
    "settings.edit_hint",
    "settings.no_results_hint",
    "settings.pixels",
    "settings.language",
    "settings.language_auto",
    "settings.scale",
    "settings.scale_auto",
    "settings.gtk_theme",
    "settings.icon_theme",
    "settings.cursor_theme",
    "settings.font",
    "settings.png_icons",
    "settings.png_icons_hint",
    "settings.wallpaper_space",
    "settings.wallpaper_waves",
    "settings.wallpaper_aurora",
    "settings.wallpaper_picture",
    "settings.wallpaper_pick",
    "settings.menubar_height",
    "settings.clock_format",
    "settings.menu_icon",
    "settings.menu_icon_hint",
    "settings.icon_size",
    "settings.magnify",
    "settings.magnify_amount",
    "settings.dock_hide",
    "settings.hide_never",
    "settings.hide_smart",
    "settings.hide_auto",
    "settings.hide_maximized",
    "settings.lock_after",
    "settings.screen_off",
    "settings.minutes",
    "settings.placeholder",
    "settings.apps_window",
    "settings.columns",
    "settings.rows",
    "settings.terminal_command",
    "settings.osc52",
    "settings.parts_hint",
    "settings.part_dock",
    "settings.part_menubar",
    "settings.part_notify",
    "settings.part_desktop",
    "settings.part_folders",
    "settings.part_search",
    "settings.part_apps",
    "settings.applying",
    "settings.restarting",
    "settings.applied",
    "settings.failed",
    "settings.resolution",
    "settings.refresh",
    "settings.hz",
    "settings.recommended",
    "settings.rotation",
    "settings.rot_normal",
    "settings.rot_left",
    "settings.rot_right",
    "settings.rot_inverted",
    "settings.display_on",
    "settings.display_primary",
    "settings.arrangement",
    "settings.side_right",
    "settings.side_left",
    "settings.side_above",
    "settings.side_below",
    "settings.side_mirror",
    "settings.keep_title",
    "settings.keep_text",
    "settings.keep",
    "settings.revert",
    "settings.layouts",
    "settings.remove",
    "settings.add_layout",
    "settings.choose",
    "settings.layout_switch",
    "settings.switch_none",
    "settings.repeat_delay",
    "settings.repeat_rate",
    "settings.numlock",
    "settings.space",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_resolve() {
        assert_eq!(Language::parse("en"), Some(Language::En));
        assert_eq!(Language::parse("ru"), Some(Language::Ru));
        assert_eq!(Language::parse("zh"), Some(Language::Zh));
        assert_eq!(Language::parse("zh_TW"), Some(Language::ZhTw));
        assert_eq!(Language::parse("zh-tw"), Some(Language::ZhTw));
        assert_eq!(Language::parse("zh_HK"), Some(Language::ZhTw));
        assert_eq!(Language::parse("zh_CN"), Some(Language::Zh));
        assert_eq!(Language::parse("auto"), Some(Language::Auto));
        assert_eq!(Language::parse("fr"), None);
        assert_eq!(Language::En.name(), "en");
        assert_eq!(Language::Auto.name(), "auto");
        // Explicit values never fall back.
        assert_eq!(Language::Ru.resolve(), Language::Ru);
        assert_eq!(Language::Zh.resolve(), Language::Zh);
        assert_eq!(Language::ZhTw.resolve(), Language::ZhTw);
    }

    #[test]
    fn every_key_has_all_languages() {
        for key in KEYS.iter().chain(crate::doctor_texts::KEYS) {
            for lang in [Language::En, Language::Ru, Language::Zh, Language::ZhTw] {
                let s = t(lang, key);
                assert!(!s.is_empty(), "{key} is empty for {lang:?}");
                assert_ne!(s, *key, "{key} fell back to the key for {lang:?}");
            }
        }
    }

    #[test]
    fn macos_style_spot_checks() {
        assert_eq!(t(Language::En, "dock.trash"), "Trash");
        assert_eq!(t(Language::Zh, "dock.trash"), "废纸篓");
        assert_eq!(t(Language::Ru, "dock.trash"), "Корзина");
        assert_eq!(t(Language::En, "app.file_manager"), "File Manager");
        assert_eq!(t(Language::Zh, "app.file_manager"), "文件管理器");
        assert_eq!(t(Language::ZhTw, "app.file_manager"), "檔案管理員");
        assert_eq!(t(Language::ZhTw, "dock.trash"), "垃圾桶");
        assert_eq!(t(Language::ZhTw, "menu.view"), "檢視");
        assert_eq!(t(Language::ZhTw, "panel.search"), "搜尋");
        assert_eq!(t(Language::En, "menu.edit"), "Edit");
        assert_eq!(t(Language::Zh, "menu.edit"), "编辑");
        // Unknown keys are visible, not blank.
        assert_eq!(t(Language::En, "not.a.key"), "not.a.key");
    }
}
