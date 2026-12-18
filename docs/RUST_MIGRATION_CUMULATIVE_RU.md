# Kepler — накопительный кандидат переноса серверной логики в Rust

## Исходная база

- Kepler backend, Stage 06, commit dc072ca8c5b9faf96a3f27e4293dfaf82ae93e13.
- Lattice Mobile (каноническая серверная реализация), commit 9fe2cd1eacf0bbb026bc4567d806e9f1ccbf4caf.
- Kepler iOS (legacy), commit c69ed38cc7526ebf81fbe79f18173e5dd511095d.
- В полученных архивах нет отдельно описанного более позднего Intelligent Journey completion; не предполагаем его содержимое.
- Инвентаризация SHA-256 модулей: contracts/migration-source-inventory.json.

## Реализовано и проверено

| Модуль | Объём |
|---|---|
| Care | Валидация и нормализация, D1 схема и индексы, 2-часовой SLA, привязка аккаунта по сессии, исходные статусы, атомарная дедупликация клиентского UUID, конфликт изменённого запроса, staff cookie + актуальная версия учётных данных, запрет cross-origin PATCH. |
| Booking recovery | Email/SMS доказательства, проверка TTL, одноразовое потребление до поиска номера, проверка связи с профилем, выдача случайного 32-байтного токена; отзыв гранта и смена первичного токена блокируют доступ. |
| Itinerary | План отелей и времени маршрута; события прибытия, выезда, заселения, межгород, Умра, зияраты, возвращение; 7 языков; primary/secondary booking token и действующая аккаунт-сессия владельца поездки. |
| Public assets | AASA, оригинальное PNG wordmark, landing /h/, /hotel/, /booking/ без доступа к персональным данным. |
| Schedule | Выбор работ по UTC для всех 1440 минут; реальный cron выключен. |
| Quote | /api/package/quote: D1 hotel + published fares, verified IGNAV cache, exact Aviasales fare identity, mixed suppliers, stay plan and public Trip Summary. q1 proof encrypted with legacy-compatible AES-GCM; supplier cost not public. |
| Commit | /api/package/quote/commit/{bookingID}: primary/secondary booking token, immutable report, D1 batch, pending/committed/idempotent/conflict. Native validation of full booking contract and saved-package report, approval scope. |
| Smart Data | Recent-search cache, direct first and connecting fallback, top eight ordered by stops, deviation, price and day; outbound month and two inbound months. |
| Nuitee quote | Server-observed cached rate and matching occupancy/date; production-shape synthetic prebook, immutable supplier provenance and exact stay; no live prebook. |
| Foundation | Cargo.lock, исправление legacy hotel oracle, устойчивые к rustfmt статические проверки, совместимость с исходным ZIP workflow и ручным preview deploy. |

## Проверки

- Rust native: 69 тестов (включая 19 itinerary, 18 Care и 1440 schedule vectors внутри 3 тестовых функций).
- WASM: cargo check, оптимизированная release сборка и фактический Wrangler dry-run.
- Python: 364 прежних/новых SQL, foundation и installer тестов плюс 5 новых SQL проверок quote/commit; четыре проверки предложенного отдельного установщика относятся к предыдущему локальному прогону, не к этому пакету.
- HTTP: 69 публичных smoke, существующие identity/flight/hotel сценарии и 24 migration HTTP запроса и 25 quote/commit/Smart HTTP запросов в изолированном workerd/D1. Wrangler dev ограничен средой (ошибка сетевых интерфейсов Node); для локальной проверки использован тот же Miniflare/workerd напрямую, без подмены ответов. В GitHub остаются стандартные Wrangler-команды.
- TypeScript oracle с синтетическими данными: scripts/generate_migration_oracle.mjs; fixtures: tests/fixtures/migration-parity.json.

## Не утверждается

Полный третий блок не закрыт. Осталось: package search/estimate и полный storefront, создание и сохранение бронирования и потребитель pending-report в Business/Core, booking control/payment orchestration, live Nuitee/IGNAV/Aviasales и синхронизация, wallet & email/SMS отправка, rewards/referral ledger, operations/support, HotelsWorker/Core/FlightHubWorker, Intelligent Journey. Нельзя выдавать локальный результат за production cutover. Ни один боевой запрос, миграция D1 или реальная публикация не выполнены.

Новые quote/commit/Smart Data маршруты работают только с KEPLER_HOTEL_FIXTURE_MODE=local-fixtures-v1; production transport выключен. Smart Data и Aviasales quote fixtures привязаны к точному URL, а Nuitee prebook fixture к точному offerId; это не подтверждение реальных тарифов. Внутренний verify_saved протестирован, но ещё не подключён к отсутствующему Rust Core сохранению. Более строго чем старый gateway: новые proof с bookingContract обязаны совпасть с trace/маршрутом/номером, старые proof без contract сохраняют legacy проверку. Некорректные даты, отсутствующее расписание, просроченные curated fares и неполные Nuitee stays отклоняются; позднее нужно дополнительно сравнить ошибочные вводы legacy.

Пока режим только fixture: Care имеет отдельный KEPLER_CARE_FIXTURE_MODE, recovery/itinerary используют KEPLER_IDENTITY_FIXTURE_MODE. Эти flags отсутствуют в checked-in wrangler.json. Для публичных статических страниц сохранены исходные публичные Cache-Control и MIME; приватные данные остаются no-store. Добавлены ограничения на объём запросов. Некоторые крайние случаи JS coercion (например, одиночные UTF-16 surrogate) и нештатные ошибки D1 не сертифицированы. Безопасность сохранена, но не обещается побайтное совпадение на всех некорректных вводах.

Следующий gate: доперенести недостающие домены, подтвердить строгий API/SQL/provider parity, пройти staging с тестовыми провайдерами и только потом согласовать production cutover и удаление legacy из iOS. iOS и Business на этом шаге не менялись.

## Установка без изменения CI

Этот архив переупакован под исходный workflow Stage 06. Ни YAML, ни установщик, ни конфигурация Cloudflare не входят в архив. После Apply запустить существующий Deploy вручную. Прежние Rust-файлы и тестовые фикстуры сохранены побайтно. Предыдущие результаты компиляции относятся к этому же Rust-коду, а не к новому запуску GitHub Actions.

## Block 03 — Booking Control & Friends (continuation, 18.12.2026)

Rust runtime modules `booking_control_http.rs`, `referral_http.rs` and pure
`kepler_package::booking_control` implement the next domain of the original
migration. Existing route URLs are preserved:

- PATCH `/api/package/booking/{bookingID}`, `/contact`, `/customization`;
- DELETE `/api/package/booking/{bookingID}` and legacy HotelsWorker client
  booking deletion alias; admin DELETE returns USE_CANCELLATION (as original);
- GET `/api/package/booking/{bookingID}/friends`, POST `/friends/redeem` and
  `/friends/credit`;
- GET `/api/package/client/account/friends` (account + device proof);
- GET `/ref/{code}` (validated invitation landing).

Booking mutation: validated primary/recovery token or owned account session,
per-booking D1 lock with original 5-minute TTL, source payload/status/token
compare-and-swap, no overwrite of verified fields, published hotel and
canonical room validation. Hotel changes on priced/paid bookings require a new
quote rather than modifying a sealed report. Deletion is limited to never-paid
unconfirmed requests, preserves the tombstone, enumerates only owned media
keys and checks both D1 stores. No production deletion is enabled.

Friends: existing 100/200 USD basket limits, confirmed identity, owner session,
no self-referral, no attribution stacking, receipt and payment-state guards,
conditional atomic ledger and gift writes, unique source keys, idempotent
retry, referral tiers, device-bound dashboard and invite codes. Rewards require
a matching paid source/mirror and approved receipt. Cancellation/refund reverses
earned rewards once; credit on an explicitly cancelled never-paid booking is
returned only when no submitted/approved receipt or paid history exists.
Cross-D1 summary is a repairable snapshot, not the authoritative ledger.

**Known gaps / intentional stricter behavior:** a gift is not marked available
again after cancellation because the existing UNIQUE(gift_id) constraint prevents
issuing a second redemption without deleting history. A reviewed schema migration
and replay test are required for reissue. Unlike the old gift path, discount
mutations require owner account, open payment window, confirmed identity and no
receipt. No price-changing hotel edit after availability checking / sealed quote.
The shared lease defends existing mutation paths, but distributed cross-D1 and R2
failure recovery, binding verification, approved-receipt lifecycle and real
production load/concurrency tests remain cutover prerequisites. Referral/credit
reconciliation runs on the fixture read paths; the Business status writer is
not yet migrated and cannot trigger it on every production transition. No
production data, configuration, providers, iOS files or workflows changed.

Test additions are inside the existing test suite and fixture SQL, not a new
Python application or installer. Existing Apply/Deploy YAML remain byte-identical.
GitHub language percentage includes test and auxiliary source bytes and is not a
measure of production Rust parity. Do not remove tests or reclassify their files
merely to improve the language bar.

Remaining work: finish the core booking/save/checkout persistence, payment and
Business status transitions, document/media workflows, communications/push/cron,
provider integration and full contract audit. Then production shadow/staging,
migration/reconciliation and controlled cutover; only after acceptance remove
server sources from the native iOS repository. Do not call this the final Rust
migration or change `PRODUCTION_READY` before these gates.

Verification for this archive:
- 75 native Rust tests, all passed; locked wasm32 compilation passed.
- Native and wasm32 Clippy completed (existing non-fatal lint warnings).
- 388 tests in existing Python/SQLite test suites, all passed; 19 new SQL regression tests.
- Actual worker-build 0.8.7 optimized release, wasm-bindgen 0.2.130, Wrangler 4.107.0.
- Wrangler dry-run of the built Worker: ~1360 KiB gzip, no production bindings.
- Local Miniflare/workerd: 69 unconfigured-preview cases, 51 migration HTTP
  requests (including both deletion aliases and Friends retries), existing
  identity/hotel/flight HTTP suite and 25 quote/commit/Smart Data requests.
  The local Wrangler dev launcher hit an environment-specific uv_interface_addresses
  failure; tests used its actual Miniflare/workerd engine directly, with synthetic
  isolated D1 databases. No production credential use.
- Existing smoke_identity entry point runs the migration HTTP suite as well,
  without editing a workflow or the quality-gate script.
