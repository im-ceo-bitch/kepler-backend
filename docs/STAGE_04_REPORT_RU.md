# Kepler Backend — Stages 03–04, расширенный кандидат

## Состояние

Накопительный snapshot Stage 01–04 на базе точного ZIP Stage 02–03. Цель — 100% собственной серверной логики Rust; Python/Shell/YAML/SQL — только QA и конфигурация, автоматически генерируемый JS WASM loader — часть Cloudflare runtime, не бизнес-логика. Действующий production Worker не изменялся. Stage 02 ожидает компиляции; Stage 03 и Stage 04 существенно расширены, **не приняты и не завершены целиком**. Номер STAGE означает текущую линию разработки, не акт приёмки.

## Stage 03: перенос существующей идентификации

- Все восемь ранее подготовленных routes сохранены.
- POST `/api/package/client/account/login`: числовой ID или подтверждённый email, PBKDF2/HMAC-SHA256 в legacy-формате, 6 попыток / 15 минут, криптографический RNG, сессия на 90 дней, привязка к device secret hash. D1 batch условно выдаёт сессию только при неизменном хеше/соли/числе итераций, отсутствии активной блокировки и конфликта устройства; ротация токена, сохранение sessionID, audit, возврат профиля только после подтверждённой привязки. SQL проверен на SQLite; реальный D1 batch и WebAssembly пока не проверены. Поведение при конкуренции усилено относительно legacy. Метаданные геолокации устройства пока не переносятся; не подставляются придуманные значения.
- GET `/api/package/client/account/security`: список действующих связанных сессий, primary/device proof, маска прав `canTerminate`, подключённые email/phone и статусы Apple/Google. Не возвращаются токен-хеши и secrets. Legacy repair несвязанных сессий и collapse старых дубликатов при чтении ещё не перенесены. 
- DELETE `/api/package/client/account/security/sessions/:sessionID`: атомарный отзыв с проверкой срока, владельца, текущего токена, устройства, секрета и primary полномочий; аудит только при успешном UPDATE в том же batch. Фактическое сохранение changes() между D1 batch statements должно пройти workerd smoke; SQLite прошёл. 
- Все операции только в local-fixtures-v1. Hosted preview и production без этих локальных привязок не получают доступ к реальным аккаунтам. Не включать fixture mode на production.
- Из 44 литеральных путей `handleClientAccountSecurity` теперь 4 fixture-only; остальные 40 остаются не перенесены. Отдельно 1 динамический route для завершения сессии и 6 прежних hotel/web/staff aliases. Всего 11 identity patterns в новом кандидате.

Осталось: регистрация/активация/booking proof, SMS/email OTP, password change и recovery, Apple/Google signature/JWKS/nonce/replay/linking, primary lifecycle и sensitive-action proofs, legacy handle reconciliation, профиль/identity card/friends, staff login/recovery/server revocation, общие ограничения входа по источнику и проверка CPU. Ни один неперенесённый endpoint не имитируется. R2 ACL остаётся Stage 07. Не переносить реальных пользователей до полноценной приёмки.

## Stage 04: Flight Intelligence

Новый `kepler-flight` crate: точная валидация flight number/route/local day/minute, выбор единственного совпадения, terminal/gate/revised/actual/baggage/aircraft, live coordinates только при airborne status, валидных границах и допустимой свежести (15 мин, не более 60 с в будущем). Источник времени с явной зоной; устаревшие координаты не возвращаются. Фильтрация истёкших рейсов с локальными +03/+05 зонами и приоритетом реального departure; доменная нормализация identity и тарифа, source labels, minor units, ограничения пассажиров/багажа, price anomaly, freshness. Часть некорректных/неявно приведённых типов отклоняется строже legacy JS. Никаких удалений каталога или финансовых записей.

- GET `/api/package/flights/detail`: формат legacy `detail`/`reason`, тестовый fixture источник и подготовленный живой transport `src/aero_provider.rs`. Transport с фиксированным HTTPS-host, запретом redirect, 8-секундным timeout на операцию и 12-секундным общим бюджетом; primary/backup с дедупликацией ключей, D1 atomic ledger, provider cooldown, отсутствие повторного расхода на 404/204/обычные сбои. Реальные вызовы запрещены константой PRODUCTION_READY=false и дополнительным rollout-флагом. D1 схемы ledger должны быть подтверждены на этапе миграции; автоматического CREATE в production нет. Оплата API не расходовалась. Transport код не исполнен в этой среде.
- GET `/api/package/flights/recommendations`: точный route или Umrah origin, параметризованные запросы по опубликованным строкам, поддержка outbound/return/paired, фильтрация expired/невалидных itineraries, скрытие top-level закупочных цен, legacy labels, no-store. Отдельная проверка структуры сегментов и публичной схемы нужна до production. Legacy schema repair/curated admin/public resolve/backup feed пока не перенесены. Hosted preview не имеет D1.
- 70 эталонных сценариев получены непосредственным выполнением исходного `flight-detail.ts`, `flight-expiration.mjs`, `curated-flights.ts`, `FlightHubWorker/src/core.js` в Node на синтетических данных. Fixture JSON сохранён, старый JS/TS runtime не включён. CI должен сравнить Rust с этим oracle. Дополнительные Rust-тесты проверяют недопустимые входы.

Осталось: полная миграция FlightHub, IGNA search/Aviasales/calendar, admin curated CRUD и публикация, чартеры/ручные фиды, storefront, airline bots, cache/purge reconciliation, FIDS из Blocks 10–14, telemetry/history and background monitoring, лимиты и реальные live integration tests всех источников. Новые APNs/Live Activities orchestration — Stage 09. Не считать Stage 04 полностью готовым.

## Что выполнено и проверено в этой среде

- 3 исходных архива / 663 file SHA-256 подтверждены повторно.
- 121 route fixtures / 484 статических сравнений, не Rust execution.
- ZIP: 18/18 исполняемых Python тестов.
- SQLite: 18 прежних + 10 login + 9 device security + 9 flight SQL = 46/46. Новых SQL-тестов 28. Включая rollback, lockout, cross-account, trusted device, primary permission, route filtering, cooldown и 32 конкурентных quota reservations с точным cap 5.
- 70 legacy flight oracle cases сформированы, **Rust parity не запускался**.
- JSON/TOML/YAML/Python AST/shell parse и preview configuration gate прошли. Проверки не заменяют Rust compilation.
- 480 исторических JS/TS/Python legacy tests из Stage 01 — не результаты этой Rust поставки.
- Нет cargo/rustc/wrangler в среде; DNS static.rust-lang.org недоступен. Cargo.lock не сгенерирован. Rust/Clippy/WASM/workerd не запускались. В CI включены все новые SQL tests, Rust workspace parity и дополнительные local HTTP cases. Если CI выявит ошибки, исправить их до merge. Не отключать lint или тесты ради зелёного статуса.
- Никаких production HTTP, миграций, секретов, координат пользователей, реальных аккаунтов и deployment.

## Поставка и дальнейшая приёмка

Полный snapshot для нового Kepler Backend, а не дельта: обновлены trusted QA scripts, новые Cargo dependencies и fixture schemas. Распаковать и применить через reviewed commit в отдельной ветке; не использовать ZIP ingestion для bootstrap. Если есть старый Cargo.lock, обновить в кандидатной ветке, затем зафиксировать реальный lock и запустить Quality Gate. Не перезаписывать текущий production и не переключать клиентские флаги. Investor Demo/Sandbox по-прежнему вне scope. Вначале получить реальные Rust CI результаты и завершить оставшиеся Stage 03–04 contracts, только затем переходить к Stage 05.
