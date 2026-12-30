# iumrah · Rust Worker для клиентского API 2.0

Комплект для проверки и отдельного развёртывания. Бизнес-логика клиентского профиля выполняется в Rust. `index.js` создан инструментом worker-build и загружает `index_bg.wasm`. Страница Telegram Mini App содержит браузерный код. В сборке нет зависимости от репозитория iOS, legacy.fetch или архивного Package Engine.

**Действующий iumrah-backend обслуживает также сайт и Business.** Не заменяйте его содержимым этой директории. При прямой замене пропадут другие точки входа и совместимость с HotelImportWorkflow. Комплект не содержит рабочих секретов, адресов баз, документов или записей клиентов. Файл `wrangler.json` в собранном комплекте выключает публичные маршруты, preview, workers.dev и cron. По умолчанию привязок хранилищ нет. Без D1 готовность вернёт 503.

## Локальная сборка

В репозитории используйте Rust 1.93.1 с целью wasm32-unknown-unknown, Node 22, worker-build 0.8.7, Wrangler 4.107.0 и Python 3.11 или новее. Ручной workflow выполняет проверки автоматически. Для повторной проверки из корня исходников выполните

```bash
set -eu
cargo test --workspace --locked
cargo check --workspace --locked --target wasm32-unknown-unknown
worker-build --release --no-opt
python3 -B scripts/smoke_client_runtime.py
python3 -B scripts/smoke_package_admin.py
python3 -B scripts/smoke_ios_rust.py
python3 -B scripts/test_telegram_storefront.py
python3 -B scripts/bundle_customer.py ../customer
cd ../customer
sha256sum -c SHA256SUMS
wrangler deploy --dry-run --outdir ../dry-stage
```

Для готового артефакта начните с проверки SHA256SUMS. Сценарий сборки требует пустую выходную папку. В параметре worker-build отключён отдельный проход wasm-opt. Профиль Cargo — release.

## Отдельный тестовый стенд

1. Выделите три новые D1 и два закрытых R2 для стенда. Заполните отдельную копию конфигурации привязками из таблицы. Не связывайте стенд с рабочими базами и очередями. Каждый файл `empty-*.sql` предназначен для однократного применения к соответствующей пустой базе. Файл HOTELS изменяет структуру таблицы team_members. Повторная установка поверх действующей D1 недопустима.
2. Оставьте служебный доступ через приватную привязку Worker. Для запроса используйте HTTPS и точный адрес из `KEPLER_CLIENT_HOST` без порта. Прямого публичного адреса у комплекта нет. Для локального запуска задайте host 127.0.0.1. Отдельно проверьте `GET /__kepler/customer/health` с ожидаемыми полями `ok=true`, `scope=rust-client`, `schema=true`. Это проверка обязательных таблиц. Поставщики и права записи проверяются отдельно.
3. Добавьте только тестовые тарифы, номера, учётные записи и ключи соответствующего окружения. Секреты задавайте в Cloudflare Secrets. Не помещайте их в Git, архив или журналы. На стенде проверяйте каждый канал на своём тестовом получателе. При несовпадении webhook с хостом стенда выдача новой ссылки Telegram прервётся.
4. Пройдите вход и восстановление, гостевой расчёт, подтверждение контакта, повтор той же брони, смену аккаунта, открытие документов владельцем и чужим пользователем, отправку чека, отмену, сообщения Care, Telegram, Wallet, сохранённые предложения и изменение тарифа. Отдельно проверьте недоступность второй D1 после первой записи. Сравните результаты со старой версией на одинаковых синтетических данных. Дублировать рабочие записи нельзя.

| Привязка | Для чего нужна |
| --- | --- |
| HOTELS_DB и empty-HOTELS.sql | Идентификация, отели, расчёт, подбор и брони, чаты, доставка |
| BOOKINGS_DB и empty-BOOKINGS.sql | Основные брони, служебные сессии, Telegram, версии предложений |
| FLIGHTS_DB и empty-FLIGHTS.sql | Авиаданные и история |
| HOTELS_MEDIA и PASSPORTS | Медиа, вложения, чеки и личные документы в закрытом R2 |
| TELEGRAM_ASSETS | Статические ресурсы прежнего Mini App через отдельную привязку сервиса, список путей в src/client_integrations_http/telegram/assets.rs |

## Параметры серверов

Для каждого профиля используйте отдельный экземпляр и независимое окружение. Нельзя смешивать клиентские, Business и тестовые переменные. В рабочем режиме запрещены параметры локальных имитаций и `KEPLER_GATEWAY`.

| Функция | Настройки |
| --- | --- |
| Клиент | KEPLER_CLIENT_MODE=rust-v1, KEPLER_CLIENT_HOST без схемы, IUMRAH_SESSION_SECRET и отдельный PACKAGE_QUOTE_SEAL_KEY. При переходе сохранить совместимость подписей и уже выпущенных ссылок |
| Контакт и вход | KEPLER_IDENTITY_PROVIDER_MODE=live-v1, DEVSMS_API_TOKEN, RESEND_API_KEY, ACCOUNT_EMAIL_FROM, ACCOUNT_EMAIL_REPLY_TO, APPLE_BUNDLE_ID, APPLE_WEB_CLIENT_ID, GOOGLE_SERVER_CLIENT_ID |
| Уведомления | KEPLER_IOS_DELIVERY=live-v1, APPLE_TEAM_ID, APNS_KEY_ID, APNS_PRIVATE_KEY, FCM_SERVICE_ACCOUNT_JSON. Для SMS и почты нужны ключи соответствующих каналов |
| Wallet | WALLET_PASS_TYPE_ID, WALLET_TEAM_ID, WALLET_CERT_PEM, WALLET_WWDR_CERT_PEM, WALLET_KEY_PEM. Проверить IUMRAH_PUBLIC_ID_ORIGIN |
| Telegram | IUMRAH_TELEGRAM_BOT_TOKEN, IUMRAH_SESSION_SECRET, TELEGRAM_LOGIN_CLIENT_ID. Адрес /api/telegram/webhook и секрет webhook согласуются с ботом. На стенде отдельный бот |
| Цены и данные | NUITEE_API_KEY, IGNAV_API_KEY, IGNAV_DAILY_SEARCH_LIMIT, TRAVELPAYOUTS_API_TOKEN, AERODATABOX_RAPIDAPI_KEY и при необходимости резервный ключ AERODATABOX_RAPIDAPI_KEY_BACKUP |
| Публичные данные и отчёты | KEPLER_PUBLIC_SERVICES_MODE=live-v1. Для генерации отчётов и классификации тем нужен GEMINI_API_KEY |
| Планировщик клиента | KEPLER_CLIENT_SCHEDULER=rust-v1 и cron `*/5 * * * *` после передачи ответственности за очереди. Время в UTC. Сбор рейсов в 01:15, аналитика в 03:00 |
| Отдельный API сотрудников | KEPLER_PACKAGE_ADMIN_MODE=rust-v1, KEPLER_PACKAGE_ADMIN_HOST, IUMRAH_SESSION_SECRET от 32 байт, BOOKINGS_DB и HOTELS_DB, IGNAV_API_KEY. Требуется действующая подписанная служебная сессия с актуальной версией доступа. Вход выполняется вне этого профиля |
| Отдельный импорт отелей | KEPLER_HOTEL_IMPORT_ADMIN=native-v1, KEPLER_HOTEL_IMPORT=native-v1, KEPLER_HOTEL_ADMIN_HOST, KEPLER_HOTEL_ADMIN_TOKEN от 32 байт, HOTELS_DB, HOTELS_MEDIA и отдельный cron каждые пять минут. Для WebP — KEPLER_HOTEL_RESIZE=webp-v1, для переводов — привязка AI |

## Переход и восстановление

Перед переходом заново зафиксируйте версию действующего Worker и маршруты. Снимите резервные копии баз и проверьте восстановление. Сравните индексы, колонки и ограничения на изолированной копии. Для существующей HOTELS_DB проверьте по отдельности добавления из migrations/local/client_booking.sql, client_care.sql, client_media.sql и client_delivery.sql. Маркер _started задаёт начало обработки новых событий. Согласуйте его с моментом остановки прежней очереди. Не применяйте client_staging_once.sql к существующей базе. Проверьте схемы Telegram и повторных попыток в BOOKINGS_DB. Не подставляйте BUSINESS_DB вместо клиентской HOTELS_DB.

Существующий сайт, прочие служебные маршруты и Business должны сохранить свои обработчики. Для клиентских путей сохраните внешний домен iumrah-backend.helloiumrah.workers.dev и передавайте запросы в новый сервис через закрытую привязку с проверенным хостом. Не передавайте служебные маркеры в клиент. Изменение действующего маршрутизатора нужно отдельно проверить на общей версии Worker. Не запускайте старый и новый обработчики очередей параллельно. Сначала завершите прежние задания импорта отелей с workflow_instance_id.

При ошибке остановите новый планировщик, верните маршруты и webhook на предыдущую версию, затем возобновите прежнюю обработку. До повтора доставки сверьте выданные сообщения и ключи идемпотентности, проверьте незавершённые записи ios_booking_claims и объекты R2. Не откатывайте рабочие данные через пустые схемы. Оставьте резервную копию cleanup до успешного сквозного теста и проверки восстановления.
