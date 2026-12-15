# Stage 02 — Rust Foundation & Deployment

## Реализовано

- Cargo workspace (корневой WASM Worker + crate kepler-routing), worker / worker-build 0.8.7. Wrangler 4.107.0 совпадает с заявленным в исходном Business диапазоном. Только Rust в серверных src/crates; SDK формирует JS glue при сборке.
- Rust-порт `resolveBackendRoute`, `isPendingCorePackage`, `isPendingHotelOperation`, `isPublicTripShare` из канонического Business `Backend/IumrahBackend/src/router.js`. Не переносит handlers, auth, storage, side effects. Сохранены 121 fixture Stage 01. Rust-тесты включают все 484 сравнения признаков, дополнительные пограничные случаи и проверку привязок.
- Foundation endpoint `/__kepler/health` (200, stage 2, productionReady=false), корень с preview marker, `/__iumrah/health` и `/__iumrah/cutover` (503), распознанные бизнес-маршруты (503), неизвестные (404), все методы кроме GET/HEAD (405). Никаких данных пользователей. HEAD без body. no-store/nosniff/noindex. Это контракт нового preview, не обещание полного HTTP-паритета legacy.
- Binding registry: HOTELS_DB, BOOKINGS_DB, FLIGHTS_DB, опциональные HOTELS_MEDIA/PASSPORTS, AI/BROWSER/IMAGES/HOTEL_IMPORT_WORKFLOW/TELEGRAM_ASSETS. Реальные D1/R2 adapters — Stage 03, остальные platform spikes — последующие этапы.
- GitHub Quality Gate, ZIP validation и publish отдельными jobs, manual preview deploy с защитой среды и отдельной конфигурацией. Действующий production Worker не является целью ни одного workflow. Нет cron, D1/R2 bindings, route cutover, secrets sync, migrations или data writes.
- Первичный Cargo.lock формируется в CI, экспортируется для коммита, последующие применения ZIP и preview требуют lockfile. Форматирование нормализуется в CI checkout; исходный архив не объявляется rustfmt-проверенным локально.

## Выполненные проверки в текущей среде

| Проверка | Результат |
|---|---|
| SHA-256 исходных архивов и серверных файлов | 3 архива, 663 записи подтверждены |
| Static route source cross-check | 121/121 путей, 484/484 сравнения |
| ZIP validation tests | 18/18 |
| Preview config | Passed |
| JSON, TOML, YAML parsing, Python AST, bash -n | Passed |
| Rust cargo test / clippy / wasm compile | NOT RUN — rustc/cargo отсутствуют, внешняя загрузка недоступна |
| Wrangler dry-run / local workerd | NOT RUN — требуют Rust toolchain и Wrangler |
| Cloudflare deployment | NOT RUN — не запрашивалось, credentials отсутствуют |

Stage 01 480 тестов — ранее сохранённый эталон исходного JavaScript/TypeScript сервера, не результат тестирования Rust. Статическая проверка маршрутных таблиц использует Python, извлекает константы/регулярные выражения из Rust, воспроизводит правила и сравнивает с fixtures; это не Rust execution. Полный CI обязателен до приёмки Stage 02. Cargo.lock, бинарник WASM и сгенерированный JS shim не создавались без реального компилятора. Версии транзитивных зависимостей и совместимость workers-rs проверяются первой сборкой.

## Риски и границы

1. Отсутствует подтверждение компиляции, типизации Cloudflare SDK и smoke в workerd. Не называть эту версию готовой к production.
2. GitHub Actions ещё не запущены в пользовательском репозитории; нужны bootstrap import и настройка repository permissions. Токен preview должен быть ограничен отдельной средой, желательно отдельным аккаунтом. Workflow guard сам по себе не является ограничением полномочий токена.
3. ZIP integrity не является подписью автора. CI выполняет Rust-код и зависимости кандидата, поэтому разрешать запись в main только доверенным лицам. CI jobs не получают production secrets; job с записью не компилирует/не запускает кандидат. GitHub Actions tags и стабильный Rust toolchain пока не закреплены на commit SHA/точной версии; зафиксировать после успешной исходной сборки.
4. `wrangler.json` и infrastructure scripts запрещены в ZIP; изменения через проверенный прямой commit. Preview-only gate будет расширен на Stage 03 для изолированных тестовых БД (не production).
5. Legacy JS/TS не копируется в новый сервер. Полная миграция 100% Rust остаётся целевой задачей этапов 03–12. SQL/CI/конфигурации и SDK glue не являются бизнес-логикой.
6. Публичный репозиторий не защищает исходный код, даже при нестандартном имени. Не публиковать secrets, реальные персональные данные, production UUID, внутренние credentials.
