# Релиз сервера PC Remote

## Что уже встроено

`rust/crates/server/build.rs` добавляет в `pc-remote-server.exe` Windows-ресурсы:

- иконку `rust/assets/pc-remote.ico` (та же, что сервер пишет в трей);
- `FileDescription`/`ProductName`/`LegalCopyright` и версию из
  `[package] version` через `winresource`.

Проверить: правый клик по exe → «Свойства» → «Подробности». Если на машине нет
`rc.exe` (Windows SDK), сборка не падает: ресурс просто не встраивается, в лог
сборки попадает предупреждение.

Версия задаётся в `rust/Cargo.toml`:

```toml
[workspace.package]
version = "0.1.0"
```

## Сборка

```powershell
cd rust
cargo build --release
```

Бинарники: `rust\target\release\pc-remote-server.exe`, `rust\target\release\test-client.exe`.
`--version` печатает версию, `--help` — все флаги.

## Подпись

Подпись требует сертификата подписи кода (обычный пользовательский сертификат
не подходит). Если он есть:

```powershell
signtool sign /fd SHA256 /f cert.pfx /p <пароль> /tr http://timestamp.digicert.com /td SHA256 `
    rust\target\release\pc-remote-server.exe
signtool verify /pa /v rust\target\release\pc-remote-server.exe
```

Без сертификата Windows покажет SmartScreen-предупреждение при первом запуске;
это ожидаемо и не влияет на работу.

## Инсталлятор

`rust/installer/pc-remote.iss` — сценарий [Inno Setup 6](https://jrsoftware.org/isinfo.php).
После `cargo build --release` в `rust/`:

```powershell
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" rust\installer\pc-remote.iss
```

Готовый установщик появится в `rust\installer\output\`. Версия приложения
берётся из `rust\target\release\pc-remote-server.exe`, поэтому
`cargo build --release` должен быть выполнен до ISCC. У самого установщика
отдельная версия: `InstallerVersion` в `pc-remote.iss` (сейчас `0.1.0.1`); она
попадает в имя `pc-remote-0.1.0.1-setup.exe` и в свойства setup-файла.

Если при запуске установщика сервер уже работает, мастер предлагает
«Переустановить» (закрыть PC Remote и продолжить) или «Отмена» (выйти, ничего
не меняя). В тихом режиме (`/VERYSILENT`) запущенный сервер не закрывается
автоматически: установка завершается ошибкой, поэтому перед smoke-тестом
сервер должен быть остановлен. Отдельного шага для автозапуска нет: его
включает сам сервер (`--install-autostart` или галочка в меню трея). В мастере
есть задачи «Создать значок на рабочем столе» и «Разрешить подключения к PC Remote в
локальной сети»: вторая добавляет правило Windows Firewall для TCP 47800
(профили private и domain), иначе телефон не сможет подключиться, хотя mDNS
будет работать. При обновлении правило пересоздаётся, при деинсталляции
удаляется. Ярлык на рабочем столе создаётся по умолчанию и удаляется вместе с
программой.

CI-джоба `Rust (fmt, clippy, test, installer smoke)` собирает release-сервер,
ставит Inno Setup 6 (если его нет на runner) и компилирует этот скрипт. Затем
`rust/installer/smoke-test.ps1` тихо устанавливает setup, проверяет наличие правила
firewall для TCP 47800 (inbound, allow, Domain/Private, LocalSubnet), ярлыка
`PC Remote` на общем рабочем столе и записи автозапуска `PC Remote Server` в
`HKCU\...\Run`, указывающей на установленный exe. Затем удаляет программу и
проверяет, что каталог `Program Files\PC Remote`, правило, ярлык и запись
автозапуска исчезли.
Готовый `pc-remote-*-setup.exe` сохраняется в артефакте `pc-remote-installer`
на 14 дней. Артефакт загружается до smoke-теста, поэтому setup остаётся
доступным для отладки, даже если тест не прошёл; при падении теста job падает.

## Android-релиз

`android/app/build.gradle.kts` читает подпись из `android/keystore.properties`
(файл в `.gitignore`):

```properties
storeFile=/absolute/path/to/release.jks
storePassword=...
keyAlias=...
keyPassword=...
```

Если файла нет, `assembleRelease` собирает неподписанный APK и не ломает CI.
С подписью:

```powershell
cd android
.\gradlew assembleRelease
```

APK: `android/app/build/outputs/apk/release/app-release.apk`. Перед публикацией
проверьте, что `apksigner verify --print-certs` показывает ожидаемый сертификат.

## Релиз на GitHub

`.github/workflows/release.yml` собирает сервер на `windows-latest` по тегу
`v*` и прикрепляет zip к релизу:

```powershell
git tag v0.1.0
git push origin v0.1.0
```

Если в репозитории заданы секреты `WINDOWS_CERT_PFX_BASE64` и
`WINDOWS_CERT_PASSWORD`, workflow подпишет exe перед упаковкой; без них
собирается неподписанный архив.
