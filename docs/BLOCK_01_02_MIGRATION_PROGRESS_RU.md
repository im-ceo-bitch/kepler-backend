# Kepler: накопительное обновление Stage 06 (блоки 01–02)

Статус: частичная реализация; НЕ закрытие блоков и НЕ допуск production.
База: kepler-backend-main 4.zip. Включено также ранее подготовленное обновление Staff Recovery & Public Identity, независимо от того, было ли оно уже применено. GitHub Actions, настройки Wrangler, схемы production, Cargo dependencies и номер этапа не изменены.

## Реализовано
- Identity: восстановление staff и публичная карточка (предыдущий патч); подтверждение телефона по бронированию (status/start/confirm); обмен проверенного email/SMS booking proof на сессию с привязкой устройства. Источник: IumrahBackend, client-account-security.ts. Используются существующие правила booking grant, OTP, сессий, D1 и провайдеров.
- Travel: очистка временного flight cache (flight-cache.ts); публичный FlightHub (/health, /v1/public/status, /v1/public/flights, /v1/public/itineraries, /v1/public/itineraries/:id, /v1/public/discoveries, /v1/public/price-history). Источник: FlightHubWorker/src/core.js, itineraries.js и маршруты Worker. Публичные данные о ценах и свежести не подменяются синтетическими тарифами. Схемы FlightHub и booking contact proof добавлены только в локальные fixtures.

## Отличия и ограничения
- Подтверждение телефона через booking token не позволяет менять контакт уже активированного аккаунта или заменять ранее подтвержденный другой телефон. Это сознательное ограничение доступа относительно legacy, требующее согласования перед production.
- Выдача сессии проверяет proof и владельца в D1 batch; проверка payload бронирования в отдельной BOOKINGS_DB и предварительная привязка контакта не входят в одну межбазовую транзакцию. Повторное использование действующего proof до срока истечения сохраняет legacy семантику.
- FlightHub read-only, без запуска ingestion, cron, внешних поставщиков, подключения production D1. Полное совпадение JS Date.parse/Number и Rust на всех входах не подтверждено. Все новые маршруты используют preview-ограничения.
- Не перенесены полностью Apple/Google sign-in/link/reauth и Web Account API; остаются проверки отдельных прав и полный parity-аудит Identity. Для Travel остаются ingestion/мониторы, синхронизация поставщиков и недостающие части Hotel/Package/Pricing; требуется полный parity-аудит.

## Проверки
266 Python/SQLite тестов, 484 статических сравнения маршрутов (121 fixture), preflight, preview и smoke seed. Новые Rust-тесты и HTTP-smoke написаны, но не запущены: в среде нет Rust toolchain, доступ к загрузке отсутствует. Нельзя утверждать, что Rust/WASM компилируется или деплой успешен. Production остается закрыт. Целевая скорость CI не измерена.
