# Blocks 03–04 — Identity & Flight Intelligence, continuation 01

База: Stage 06 + Fix 05 + Fix 07 + Block 02 Foundation Completion 01, как реконструировано из предоставленных архивов. Состояние реального main неизвестно. STAGE остаётся 06; workflow CI Performance и прежние движки не меняются. Это продолжение, не полная приёмка Blocks 03–04.

## Block 03

- `GET /api/package/client/account/public-card`: проверка существующего bearer session, формирование подписанной ссылки с legacy SHA-256/HMAC-SHA256 и base64url без padding. Используется канонический origin https://iumrah.app; custom origin и публичный resolver карточки с данными поездок ещё не перенесены. При отсутствии ключа возвращается 503, а не неподписанная ссылка. Ключи не добавляются в hosted preview. Тестовый ключ синтетический.
- `POST .../apple/unlink`, `POST .../google/unlink`: повторная атомарная проверка сессии, владельца, срока, primary device и device secret hash в D1 batch; запись security audit и удаление только своей привязки. Идемпотентное отвязывание сохраняет legacy ответ. Не реализует OAuth login/link, не отзывает токен у внешнего провайдера (как в исходной операции). Никаких вызовов Apple/Google. Все три маршрута ограничены local-fixtures-v1.

## Block 04

- `POST /api/package/flights/search`: валидация маршрута, дат, пассажиров, cabin, baggage/price/time/airline preferences; широкая историческая search identity (market US, self transfer true) с точным JSON-порядком для существующих SHA-256 D1 cache keys. Прочие фильтры проверяются, но не дробят кеш, как в исходном IGNAV customer search. Чтение только свежего кеша через параметризованный SQL, удаление вылетевших рейсов из выдачи, сохранение cache metadata. Не выдумывает предложения при miss; возвращает FLIGHT_PROVIDER_NOT_CONFIGURED/503. Существующий Rust flight_expired использует известные смещения аэропортов, для остальных fallback UTC; полный legacy timezone parity ещё не подтверждён. Не реализованы provider transport, provider normalization, budget/lock/write/cleanup, Aviasales, FlightHub и admin curation. Только local-fixtures-v1.

## Источники

Business ZIP: `Backend/IumrahBackend/package-engine/src/client-account-security.ts`, `public-identity.ts`, `ignav-flights.ts`, `flight-cache.ts`. Используются существующие D1 schema/fixture names, никаких миграций production. API-маршруты, ранее перенесённые в Rust, сохраняются. Client и Business исходники не меняются.

## Проверки

- 141 Python/SQLite tests (126 прежних + 15 новых); 121 route fixture / 484 статических сравнений; обе smoke seed базы; синтаксис Python, shell, JSON, TOML, YAML; установка ZIP через фактический inline installer из `.github/workflows/apply-backend-update.yml` на реконструированной базе.
- Новые native Rust regression tests (7) и новые local HTTP проверки добавлены в существующий CI. Rust/WASM/Clippy, реальный workerd HTTP, GitHub deployment и 180-секундное время не запускались здесь: rustc/cargo/workerd отсутствуют, static.rust-lang.org не разрешается. Не считать результаты Python результатами Rust CI.
- Никакие проверки не отключены. Hosted preview остаётся без production binding, `PRODUCTION_READY=false`.

## Остаток

Identity: 32 из 44 литеральных account paths ещё не перенесены; реализованные пути fixture-only. Остаются activation/registration, OTP, OAuth/JWKS, primary recovery, device registration, friends/wallet, staff lifecycle и public resolver. Flight: 5 из 11 записей инвентаря ещё not-migrated; search частичный, detail transport закрыт; namespaces содержат несколько операций. Нельзя считать эти два блока завершёнными до реального CI и полного переноса.

Установка одним ZIP после Block 02, строго без обхода before hashes. Если текущий main отличается, нужен свежий снимок. Не менять workflows и не переключать production.
