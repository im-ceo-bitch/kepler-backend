# Kepler Backend Reconstruction 1.0 — 12 этапов

Модульный монолит Rust / workers-rs, Cloudflare Worker. Сохранить действующие API, D1, R2, идентификаторы, бизнес-правила, авторизацию. Каждый этап принимается по тестам и обсуждается перед переносом следующего. Не создавать фиктивные реализации.

| Этап | Результат | Критерий приёмки |
|---|---|---|
| 01 Audit & Contract Freeze | Эталон архивов, тестов, маршрутных правил, привязок | Локальная база воспроизводится; production-схема и полные API-контракты ещё подлежат проверке |
| 02 Rust Foundation & Deployment | Cargo workspace, routing, CI, ZIP ingestion, отдельный preview Worker | fmt, clippy, test, wasm build; parity маршрутизации; без production-секретов в CI |
| 03 Storage, Identity & Security | D1/R2, аккаунты, сессии, права, вход и восстановление | Совместимость существующих сессий и идентификаторов; cross-account negative tests |
| 04 Flight Intelligence | Каталог, мониторы, поставщики, FIDS, tracking | Совпадение результатов по фиксированным ответам; лимиты и таймауты; отсутствие вымышленных данных |
| 05 Hotel Intelligence | Каталог, тарифы, поставщики, импорт, media | Паритет тарифов, Workflow/Browser binding spike и тесты |
| 06 Package & Pricing | Динамические пакеты, конфигуратор, комиссии, котировки | Денежный паритет в минимальных единицах; сохранение округлений, скидок и правил |
| 07 Booking, Payment & Documents | Статусы, платежи, возвраты, документы, Wallet | Idempotency, авторизация, совместимость старых бронирований, отсутствие двойных списаний |
| 08 Journey & Business Operations | Маршруты, услуги, предложения и бизнес-процессы | Паритет клиентских и Business-контрактов, роли и переходы |
| 09 Communications & Integrations | APNs, email, SMS, Telegram, Care, Advisor, eSIM, cron | Outbox, повторная доставка, дедупликация, сохранение Kelvin bridge; один активный scheduler |
| 10 Family Intelligence | Семья, согласия, Locator, события | Изоляция, отзыв, срок, защита координат, отдельный сценарий несовершеннолетних |
| 11 Compatibility & Performance | Differential tests, security, нагрузка | Полные контракты, read-only comparison без внешних эффектов, тесты на копии данных |
| 12 Production Migration & Release | Контролируемое переключение, rollback, единый deploy | Проверенный backup/restore, один writer/cron, health checks, проверка iOS/Business/Web, отключение старых deploy после приёмки |

Investor Demo и продуктовый Sandbox исключены. Технический preview/staging необходим для миграции, не является продуктовым Sandbox. До этапа 12 существующий production Worker не заменять. Архивы обновлений в новом репозитории применять только после проверки пути, размера, контрольных сумм, разрешённых файлов; workflows и секреты защищать отдельно. Автоматическое production-развёртывание только через центральный репозиторий и после quality gate. Rollback кода не восстанавливает D1 автоматически. Не переносить production данные в публичный репозиторий.

Текущее состояние: Stage 01 локальный эталон; Stage 02 ожидает Rust CI; Stage 03–04 частичный перенос (незакрытые контракты сохраняются); Stage 05–06 частичный перенос (см. STAGE_05_06_REPORT.md). Номер STAGE не означает приёмку. Production закрыт.


Дополнение 16.12.2026: [Block 02 Foundation Completion](BLOCK_02_FOUNDATION_COMPLETION_RU.md) — усиление уже существующего фундамента на кумулятивной базе Stage 06, без отката остальных движков. Приёмка требует полного CI и preview health; правила реконструкции и ZIP-доставки зафиксированы в отчёте.

Дополнение 16.12.2026: [Blocks 03–04 Continuation 01](BLOCK_03_04_CONTINUATION_RU.md) — частичный перенос signed public card, account unlink и legacy cache-backed search; приёмка не выполнена.


### Blocks 03–04: parity candidate 02

См. `BLOCK_03_04_PARITY_02_RU.md`: перенос регистрации устройств, legacy sessions, Aviasales и IGNAV customer search. Блоки не приняты в production до полной миграции и успешного CI.
