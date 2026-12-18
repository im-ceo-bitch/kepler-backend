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
