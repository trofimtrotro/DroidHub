# DroidHub

Лёгкий лаунчер официального Android Emulator для Windows 11 с тёмным Win32-интерфейсом и одним окном-хабом.

DroidHub запускает эмулятор, открывает рабочий стол Android в родном окне, устанавливает приложения из APK и наборов сплитов, показывает установленные приложения плитками и открывает каждое приложение в отдельном окне через scrcpy.

## Возможности

- Одно окно **DroidHub** без трея: статус эмулятора, кнопки «Рабочий стол», «Настройки», «Установить APK», «Остановить».
- **Рабочий стол** — родное окно Android Emulator с домашним экраном Android.
- **Плитки приложений** — установленные приложения открываются в отдельных окнах scrcpy на виртуальном дисплее; список и иконки сохраняются в `apps.toml` и `icons\`.
- **Установка APK**: одиночный `.apk`, а также `.apkm`, `.xapk`, `.apks` со структурой `base.apk + config.*`. Поддерживаются drag-and-drop в окно хаба, выбор файла через диалог и открытие файла двойным кликом (через «Открыть с помощью»).
- **Настройки эмулятора**: ОЗУ, число ядер, режим GPU (`host`/`auto`), масштаб анимаций, клавиатура scrcpy (`sdk`/`uhid`), быстрый запуск со снапшотом, папка AVD.
- **Снапшоты**: при штатном завершении сохраняется `default_boot`; после закрытия хаба и всех окон приложений/рабочего стола эмулятор сохраняет снапшот и завершается.
- **Горячие клавиши в окне приложения** (scrcpy): Назад — `Alt+B` / ПКМ / `Alt+Backspace`, Домой — `Alt+H` / СКМ, Недавние — `Alt+S`; переключение раскладки — `Ctrl+Space` (если в Android настроены несколько раскладок для физической клавиатуры).

## Установка

Готовый установщик `DroidHub-Setup-0.1.0.exe` публикуется в разделе **Releases**.

- Установка для текущего пользователя в `%LOCALAPPDATA%\Programs\DroidHub` (администратор не требуется).
- Создаётся ярлык **DroidHub** на рабочем столе и в меню «Пуск», а также ассоциация «Открыть с помощью» для `.apk`, `.apkm`, `.xapk`, `.apks`. Ключи `UserChoice` не изменяются: в Windows 11 при первом открытии APK выберите «Открыть с помощью» → DroidHub → «Всегда».
- В установщик входят Android Emulator, platform-tools, системный образ `android-30/google_apis/x86_64`, scrcpy и чистый шаблон AVD. Данные пользователей и установленные приложения в установщик не входят.
- При первом нажатии «Рабочий стол» создаётся чистый AVD и выполняется первичная загрузка Android (может занять пару минут). Дальше используется быстрый запуск из снапшота.

Требования: Windows 10/11 x64 с включённой аппаратной виртуализацией (WHPX).

## Портативная раскладка

```text
DroidHub\
  droidlite.exe
  config.toml
  apps.toml
  avd\droid.avd\       # AVD и снапшоты
  sdk\                 # emulator, platform-tools, system image
  scrcpy\
  logs\
  icons\
  userhome\
```

Относительные пути в `config.toml` вычисляются от папки exe. Дочерние процессы получают портативные `ANDROID_SDK_ROOT`, `ANDROID_HOME`, `ANDROID_AVD_HOME`, `ANDROID_USER_HOME`, `TEMP`, `TMP` и `ANDROID_ADB_SERVER_PORT=5038`.

## Команды

```powershell
droidlite.exe                         # открыть DroidHub
droidlite.exe --start                 # открыть DroidHub и рабочий стол
droidlite.exe --cold-start            # холодный запуск без загрузки снапшота
droidlite.exe path\to\app.apk         # открыть DroidHub и установить APK
droidlite.exe --launch com.example.app
droidlite.exe --register              # добавить в «Открыть с помощью»
droidlite.exe --unregister            # убрать ассоциации
```

## Сборка из исходников

Проверенный тулчейн: `stable-x86_64-pc-windows-gnu`, Rust/Cargo 1.100.1. Для встраивания иконки (`build.rs`) нужен `windres` из mingw-w64 в `PATH`.

```powershell
cargo test --locked
cargo build --release --locked
```

Готовый `target\release\droidlite.exe` кладётся в корень портативной установки рядом с `sdk\` и `scrcpy\`.

Основные зависимости: `windows-sys 0.101.0`, `serde`, `toml`, `apk-info 1.1.1` (зафиксированы в `Cargo.lock`).

## Сборка установщика

Нужен [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`ISCC.exe`).

```powershell
# RuntimeRoot — папка, где лежат droidlite.exe, sdk\ и scrcpy\
powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1 -RuntimeRoot C:\path\to\runtime
```

Результат появится в `dist\DroidHub-Setup-0.1.0.exe`. Сценарий установщика — `installer\DroidHub.iss`; чистые шаблоны `config.toml` и AVD лежат в `installer\`.

## Лицензия

Код проекта распространяется по лицензии MIT (см. `LICENSE`). В установщик входят сторонние компоненты (Android Emulator, platform-tools, системный образ Android, scrcpy) — они распространяются на условиях их собственных лицензий; файл лицензии scrcpy находится в `scrcpy\LICENSE.txt`.
