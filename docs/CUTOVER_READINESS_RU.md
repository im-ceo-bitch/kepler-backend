# Kepler Backend — checkpoint перед Block 04

**Статус: NOT READY. Это рабочий снимок, не релиз и не архив для автоматического Apply.**

## База

- kepler-backend-main 2.zip, commit dc072ca8c5b9faf96a3f27e4293dfaf82ae93e13.
- kepler-ios-main(20261218-052708).zip и lattice-mobile-main(20261218-052707).zip.
- Последний доступный накопительный патч kepler-backend-update-rust-block-03-booking-friends.zip (44 файла кода/тестов и манифест). Предыдущий ответ описывал более новые изменения создания брони, пакетов, паспортов, переписки и квитанций, но их рабочие файлы не обнаружены в текущем контейнере или поиске файлов. Они не входят в этот checkpoint и не считаются восстановленными.

## Новая работа

- `src/chat_paging.rs`: контракт курсора, фильтрация unread, область брони/аккаунта, reset при смене версии области, 200 записей на страницу, проверка rowid.
- `src/chat_incremental.rs`: D1-адаптер чтения сообщений и подтверждений прочтения по предварительно авторизованной области. Не подключён к HTTP, поскольку полного проверенного обработчика авторизации чатов в доступном Rust-снимке нет.
- `src/notification_sound.rs`: перенос сохранения и начальной установки предпочтения звука APNs, изоляция по токену/bundle/environment, пакетная загрузка и default при отсутствии предпочтения. Не подключён к регистрации устройств или APNs-транспорту.
- `src/lib.rs`: декларации этих модулей; production gate сохранён.
- Никаких новых зависимостей Cargo, изменений YAML, установщика, Cloudflare-конфигурации, TestFlight, схем production или iOS-исходников.

## Проверки текущего сеанса

- 388 существующих Python/SQLite-тестов: PASS до и после добавления новых модулей.
- 484 статических сравнения маршрутов, preview/preflight и SQL seed: PASS. После добавления модулей preview, route и preflight повторены: PASS.
- 6 оригинальных Node-тестов chat-incremental и notification-sound: PASS на исходном JavaScript (не Rust).
- 9 новых проверок SQL непосредственно из написанных Rust-модулей: PASS в SQLite. Проверены 601/602 сообщения без дубликатов, изоляция чужой брони, read receipts, seed без перезаписи, разные bundle/environment.
- 6 новых Rust unit tests написаны, НЕ запущены. Rust/cargo отсутствуют; DNS для static.rust-lang.org недоступен. Нет новой WASM-сборки, HTTP/Cloudflare staging или iOS Xcode build. Не утверждается, что новый Rust-код компилируется.

## Cutover: реальные блокеры

| Gate | Evidence | Status |
|---|---|---|
| Rust runtime language | src/crates содержат только Rust среди исполняемых исходников | PASS по структуре, не по полноте |
| Production ready | src/lib.rs: PRODUCTION_READY=false; /__iumrah/health и /__iumrah/cutover возвращают MIGRATION_INCOMPLETE | BLOCKED |
| Production bindings | wrangler.json: kepler-backend-preview, routes=[], crons=[], нет production D1/R2 | BLOCKED |
| Полнота HTTP | fallback MODULE_NOT_MIGRATED; fixture flags в booking/account/quote и других доменах | BLOCKED |
| Core | отсутствует подтверждённый полный перенос создания брони, сохранённых пакетов, платежей/квитанций, документов и чатов в доступном архиве | BLOCKED |
| Communications | APNs/FCM, booking email/SMS outbox, Telegram, wallet и scheduled jobs требуют полной интеграции | BLOCKED |
| Public services | исходный Business public-services.js и advisor-provider.js; Rust dispatcher не покрывает namespace полностью | BLOCKED |
| Provider parity | live IGNAV/Aviasales/Nuitee и production D1/R2 не проверены | BLOCKED |
| Data & rollback | нет проверенного production fingerprint, снимка D1/R2, проверенного переключения и rollback | BLOCKED |
| iOS | нет Xcode и подтверждённой сборки на Rust API | BLOCKED |

## Очистка iOS

В iOS ZIP 106 файлов Backend/ (1 373 037 байт), из них 42 TypeScript. Уже существует `scripts/remove-legacy-configurator.sh`. На локальной копии запущен только `--dry-run`; список 107 файлов (106 Backend + устаревший deploy-package-engine.yml) сохранён отдельно. В GitHub ничего не изменено. Не запускать `--apply` до подтверждённого production cutover. Существующий ZIP-распаковщик не следует менять ради удаления файлов; при завершении можно использовать имеющийся скрипт и review git diff. Удаление устаревшего серверного workflow относится только к финальной очистке, не к TestFlight.

## Следующая проверка

1. Восстановить отсутствующий worktree предыдущего сеанса или повторно перенести его по каноническим исходникам; не подменять отсутствующие модули заглушками.
2. `cargo check --workspace --target wasm32-unknown-unknown --locked`, `cargo test --workspace --locked`, Clippy, release Worker, HTTP с изолированной D1/R2. Подключить новые модули к авторизованным маршрутам и transport только после тестов.
3. Закрыть оставшиеся домены, подтвердить API parity и provider contracts. Не переключать production на fixture-режим.
4. Подтвердить staging, production binding/schema fingerprint, резервное копирование и rollback, затем контролируемое переключение.
5. Проверить iOS и Business на production Rust API, после этого выполнить существующий dry-run/cleanup и собрать TestFlight.

Содержимое `candidate/` — накопительные изменённые файлы относительно исходного backend, а не полный репозиторий. Не загружать этот checkpoint в GitHub. Финальный ZIP будет возможен только после закрытия блокеров.

## Дополнение: Public Services (следующий сеанс)

- `src/public_services.rs` — Rust-контракт маршрутов `/api/services`: health, FX, prayer, weather, Advisor translations/audio. Валидация дат, городов, языков, допустимых ключей и URL, фильтрация live-ответов, каталог fallback.
- `src/public_services_http.rs` — HTTP-адаптер с фиксированными upstream, запретом редиректов, таймаутами, ограничением размера ответа, безопасными заголовками и явным opt-in для сетевых вызовов в preview (`KEPLER_PUBLIC_SERVICES_MODE=live-v1`). Подключён к fetch dispatcher. Сохраняет существующий production gate. Не включает платные или production-провайдеры.
- `src/advisor_catalog.json` — точная копия канонических данных: 1530 переводов и 180 аудиозаписей, по 9 языков; `src/advisor_public_anon.txt` — существующий публичный RLS anon key, не service-role key. Добавлена прямая зависимость `url` уже присутствующей в lock версии; lock скорректирован, но Cargo не запускался.
- 18 эталонных сценариев получены выполнением исходного JS; Rust-тесты на них написаны, не запущены. Шесть исходных JS-тестов public services прошли. Точное равенство каталога подтверждено Python. Повторно прошли 388 существующих Python/SQLite-тестов, 484 статических сравнения маршрутов, preflight и smoke seed.
- Отличия, требующие проверки: аудио буферизуется с жёстким пределом 25 MiB вместо сквозного стриминга; upstream Cloudflare cache options пока не перенесены. Сетевые вызовы в preview выключены по умолчанию. Не считать полным паритетом до проверки Rust/WASM и HTTP.
- Cargo/Rust отсутствуют, DNS загрузки toolchain недоступен; GitHub Actions недоступен в текущей сессии. Production и iOS не изменены. Оба YAML, apply_update.py и wrangler.json побайтно совпадают с оригинальным ZIP.
