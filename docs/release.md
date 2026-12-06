# Релиз сервера PC Remote

## Что уже встроено

`crates/server/build.rs` добавляет в `pc-remote-server.exe` Windows-ресурсы:

- иконку `assets/pc-remote.ico` (та же, что сервер пишет в трей);
- `FileDescription`/`ProductName`/`LegalCopyright` и версию из
  `[package] version` через `winresource`.

Проверить: правый клик по exe → «Свойства» → «Подробности». Если на машине нет
`rc.exe` (Windows SDK), сборка не падает: ресурс просто не встраивается, в лог
сборки попадает предупреждение.

Версия задаётся в `Cargo.toml`:

```toml
[workspace.package]
version = "0.1.0"
```

## Сборка

```powershell
cargo build --release
```

Бинарники: `target\release\pc-remote-server.exe`, `target\release\test-client.exe`.
`--version` печатает версию, `--help` — все флаги.

## Подпись

Подпись требует сертификата подписи кода (обычный пользовательский сертификат
не подходит). Если он есть:

```powershell
signtool sign /fd SHA256 /f cert.pfx /p <пароль> /tr http://timestamp.digicert.com /td SHA256 `
    target\release\pc-remote-server.exe
signtool verify /pa /v target\release\pc-remote-server.exe
```

Без сертификата Windows покажет SmartScreen-предупреждение при первом запуске;
это ожидаемо и не влияет на работу.

## Инсталлятор

`installer/pc-remote.iss` — сценарий [Inno Setup 6](https://jrsoftware.org/isinfo.php).
После `cargo build --release`:

```powershell
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" installer\pc-remote.iss
```

Готовый установщик появится в `installer\output\`. Отдельного шага для
автозапуска нет: его включает сам сервер (`--install-autostart` или галочка в
меню трея).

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
