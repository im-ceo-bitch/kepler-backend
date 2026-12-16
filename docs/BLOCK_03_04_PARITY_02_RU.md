# Blocks 03–04 — перенос функциональности (кандидат, не production acceptance)

## База и ограничения

STAGE 06 сохраняется. Delta применяется после `kepler-backend-update-06-block-03-04-continuation-01.zip`. Все прежние модули, маршрутизация, workflow, compatibility_date 2026-07-08 и preview-only конфигурация сохраняются. `PRODUCTION_READY=false`; реальные базы, секреты, маршруты и cron не меняются. Не отключать оригинальные серверы. Цель полного CI/CD при прогретом кеше — 180 секунд; замера новой сборки нет.

Источник — неизменённые файлы оригинального Business-архива `lattice-mobile-main 2.zip`, `Backend/IumrahBackend/package-engine/src`. В `scripts/check_block_03_04_oracles.py` закреплены SHA-256 исходных файлов, контрольные запросы и воспроизводимое сравнение эталонов. Нативный Swift не менялся.

## 03. Identity / Security

- POST `/api/package/client/account/security/register`: привязка устройства к действующему токену, сохранение логического session ID, смена токена без дублирования сессии, существующие D1 таблицы. Неверный секрет, чужая или отозванная сессия не могут изменить данные. Основное устройство не назначается повторно при регистрации другого устройства.
- GET `/api/package/client/account/security`: восстановление отсутствующих legacy session handles, удаление дублей связанных сессий с сохранением текущей, проверка действующего подтверждения устройства до и после записи.
- SQL выполняется в транзакционном D1 batch; отдельная проверка итогового состояния. Изолированные smoke-проверки зарегистрированы в существующем CI.

## 04. Flight Intelligence

- GET `/api/package/flights/data`: Aviasales / Travelpayouts Data API, оригинальные query-форматы offers/direct/calendar, sparse calendar fallback, сохранение наблюдаемой цены и фактически известной обратной части; без выдумывания рейсов. Фиксированный upstream origin, ограничение времени и размера ответа, ключ только на сервере.
- POST `/api/package/flights/search`: оригинальное широкое IGNAV-формирование запроса, стабильный SHA-256 cache key, реальные provider transport/normalizer, 1–2 legs/open-jaw, проверенные общие тарифы группы, сегменты/пересадки, UTC и IANA wall time, календарная минимальная наблюдаемая цена, TTL 12h, существующие таблицы usage и search lock. Используется `chrono-tz` для IANA правил; новые зависимости еще не скомпилированы. SQL DDL для двух прежних таблиц добавлен только в изолированные тестовые fixtures, не в production.
- Локальный transport fixture только при preview flag; настоящие upstream calls gated до одобренного переключения production и настройки секретов. Автоматической активации production нет.
- Осознанные защитные отличия: при занятой блокировке после bounded wait вернуть retryable error, а не покупать второй параллельный поиск; renewal и CAS release защищают новый lease, CAS кеша защищает свежую запись. Raw upstream errors ограничены/редактируются, ключ не передаётся клиенту. Размеры HTTP-запросов/ответов ограничены. Ошибки базы в cache lock не разрешают платный запрос. Это изменения безопасности, не заявление абсолютного побайтового паритета всех ошибок.

## Проверки

Локально выполнено: 177 Python/SQLite тестов (141 ранее + 19 registration/legacy sessions + 17 IGNAV cache/lease/calendar/ledger), 121 маршрутная fixture / 484 статических сравнения, два SQLite seed, проверка preview/release preflight и синтаксиса Python/Shell/JSON/TOML/YAML. 22 сценария исполнены оригинальным TypeScript в Node с синтетическими upstream ответами; эталоны воспроизведены байт-в-байт. Это не проверка исполнения Rust.

В CI добавлены native Rust parity tests на эти 22 эталона и HTTP smoke cases на registration, Aviasales и IGNAV miss/hit. Существующий CI выполняет WASM/native compile, Clippy, тесты, Cloudflare bundle, изолированные HTTP smoke и проверку целостности. В среде подготовки нет Rust/Cargo/workerd и доступа к настоящему CI; эти проверки не выполнялись локально. Окончательный результат публикации неизвестен.

## Что еще требуется для acceptance

Block 03: полный lifecycle аккаунтов, signup/activation, Apple/Google OAuth linking/sign-in, OTP, остальные исходные маршруты, роли/права и реальная интеграционная проверка. Block 04: FlightHub/FIDS, staff curation, admin API, расписания, cleanup/cron и полная проверка существующих провайдеров/БД в защищенном staging. Точный оставшийся scope — в route inventory; не считать эти блоки завершенными. Не считать успешные SQL/static проверки заменой Rust/WASM/HTTP.
