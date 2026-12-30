# Как запустить движок Vistokrat

[English](HOWTOINSTALL.md) · **Русский**

Нужны стабильный Rust с Cargo и компилятор C для встроенной SQLite. В Windows используйте MSVC с компонентами C++ и Windows SDK. В Ubuntu достаточно пакета `build-essential` и [установки Rust](https://www.rust-lang.org/tools/install). Для двух дополнительных тестовых файлов нужен Python 3 со стандартной библиотекой.

## Первый запуск

Эта версия движка (`0.1.1+2`) совместима с сервером `0.2.1`. Проверьте, что в файле сервера `engine.rev` указано `v0.1.1+2`. Пересоберите образ сервера вместе с его исполняемым файлом `room`. В [описании интерфейса](ICD.ru.md) показано, как сервер закрепляет условия каждой комнаты. После загрузки зависимостей проверьте мост командой `cargo test --locked --offline --test online_votes`.

Для отката верните сервер `v0.2.0` вместе с движком `v0.1.1`. Завершите активные партии до остановки сервера. Для возврата к предыдущему клиенту используйте соответствующий тег `v0.1.15+31` в отдельной рабочей копии.

Откройте каталог с [Cargo.toml](Cargo.toml). Команды ниже выполняются из него. Для доступа к зависимостям при первом запуске нужен интернет.

```sh
cargo fetch --locked
cargo test --locked --offline
cargo run --locked --offline --example vistokrat
python -B -m unittest -v tests/test_math.py tests/test_practice.py
```

В Linux используйте `python3`, если команда `python` не установлена. Для тестов оставьте стандартный локальный каталог Cargo `target/`. Если задан внешний `CARGO_TARGET_DIR`, создайте пустой `target/` в корне движка перед запуском. Там тесты размещают временные базы.

* Успешный пример заканчивается строкой `Rejected illegal move | state and score unchanged | replay OK`.
* `tests/test_math.py` вызывает `rustc` для `src/math.rs`. Путь к движку определяется по расположению теста. Суффикс `.exe` временной программы задаёт только имя файла.
* `tests/test_practice.py` запускает `cargo test --locked --offline --test practice`, включая проверку ошибочных решений и восстановления журнала.
* Долгий замер силы ботов выполняется отдельно через `cargo test --release --locked matched_deals -- --ignored --nocapture`. В обычной сводке это ожидаемый пропуск.

## Выбор сборки

| Цель | Команда | Результат |
| --- | --- | --- |
| Нативные тесты клиента в Windows | `cargo build --locked --lib` | `target/debug/preferans_engine.dll` |
| Linux x86_64 на машине этой архитектуры | `cargo build --release --locked --lib --bin room --bin inspect` | `target/release/libpreferans_engine.so`, `room`, `inspect` |
| Отладка отдельного сценария | `cargo test --locked --test online_votes` | Запуск настоящего процесса `room` на временных столах |

Android требует SDK, NDK, `cargo-ndk` и целевые платформы Rust. Сборку нужной архитектуры запускайте по инструкции репозитория `mobile`. Библиотека Linux из GitHub Actions предназначена для Linux. Сборка Docker из соседнего репозитория `server` использует исходники `engine`.

## Диагностика

В отладчике откройте `examples/vistokrat.rs` и поставьте точку останова в `src/api.rs` на вызове `service::execute`. Для проверки подготовленной тестовой базы используйте `cargo run --locked --bin inspect -- path/to/preferans.sqlite`. Если добавить аргумент с идентификатором партии, утилита проверит её повтор. Она открывает существующую базу только для чтения. Не добавляйте базы и вывод диагностики в Git.
