# Перенос серверной части iumrah для iOS

Этот документ сопоставляет содержимое `cleanup/Backend/PackageEngine/src` в архиве iOS с исходниками Rust в kepler-backend. Он охватывает 42 файла TypeScript. В 35 есть код, описания типов или ресурсы, ещё 7 файлов имеют нулевой размер. Реализации в таблицах включают ранее существовавшие модули Rust. Наличие модуля означает, что в коде есть соответствующая функция. Оно само по себе не подтверждает совпадение всех ответов, подключение внешнего сервиса или готовность к выпуску.

**До удаления cleanup сохраните отдельно исходный архив.** В нём остаются исходные шаблоны писем, файлы Apple Wallet, прежний контракт Telegram, административные операции и задания по расписанию. Копия пригодится также для сверки миграций и тестовых данных. Разворачивать этот TypeScript рядом с Rust для локальной проверки новых обработчиков не требуется.

## Маршрутизация и учётная запись

В первом столбце приведены имена исходных файлов с опущенным расширением `.ts`. Пути во втором столбце указаны относительно корня репозитория Rust. Для компактности в перечнях нескольких файлов повторяющаяся директория опущена.

| Исходный файл | Rust | Что реализовано и что осталось |
|---|---|---|
| `index` | `src/lib.rs`, `crates/routing/src/lib.rs` | Обработчики подключены через общий Worker. Проверку состояния конфигуратора выполняет `src/client_package_http.rs`. Отдельно проверяются методы HTTP и режимы предварительного просмотра. Маршруты, для которых есть только строка в реестре, требуют проверки фактического обработчика. |
| `env`, `d1` | `src/bindings.rs`, `src/storage.rs`, `migrations/baseline/` | Существующие привязки Cloudflare D1 и R2. Параметры окружения и секреты задаются отдельно. |
| `admin-auth` | `src/package_admin.rs`, `src/care_http.rs`, `crates/identity/src/lib.rs` | Подписанная сессия superadmin, время действия и актуальная версия учётных данных. Отдельный домен и проверка Origin. |
| `client-account-security` | `src/registration_http.rs`, `booking_session_http.rs`, `booking_phone_http.rs`, `security_http.rs`, `device_registration_http.rs`, `oauth_http.rs`, `recovery_http.rs`, `primary_recovery_http.rs`, `credential_http.rs`, `contact_http.rs`, `account_links_http.rs` | Регистрация, привязка брони, контакты, устройства, сессии, восстановление и внешние способы входа. Для подтверждения работоспособности у поставщиков нужны проверки с их тестовыми учётными данными. |
| `public-identity` | `src/public_identity_http.rs`, `crates/identity/src/public_card.rs` | Публичное представление iumrah ID. Оно отделено от личной карточки и сессии. |
| `wallet-pass`, `wallet-pass-assets` | `src/client_wallet_http.rs`, `crates/identity/src/wallet.rs`, `wallet_assets/` | Создание файла .pkpass для владельца аккаунта. Восемь исходных PNG. Проверены манифест и CMS с тестовыми сертификатами. Реальный выпуск и добавление на iPhone не проверялись. |

## Бронирование и поддержка

| Исходный файл | Rust | Что реализовано и что осталось |
|---|---|---|
| `booking-contact-verification`, `booking-email-verification` | `src/guest_contact_http.rs`, `src/contact_delivery.rs`, `crates/identity/src/guest.rs` | Обработка кода гостя по SMS и почте, проверка и привязка подтверждённого контакта. В локальном режиме отправка реальных кодов отключена. Для проверки подтверждения используются подготовленные тестовые записи. |
| `booking-gateway` | `src/quote_gateway_http.rs`, `src/booking_identity.rs`, `crates/pricing/src/booking_quote.rs` | Проверка предложения и привязка отчёта о цене к поездке. Если поездки ещё нет, отчёт хранится в `pending_package_pricing_reports`. |
| `booking-control` | `src/booking_control_http.rs`, `crates/package/src/booking_control.rs`, `src/booking_checkout_http.rs` | Контакты, выбор отеля, настройки, ограничения изменения или удаления брони. Запрос на отмену создаёт запись для рассмотрения. Он не изменяет статус оплаты и не переводит деньги. |
| `booking-share` | `src/booking_share_http.rs`, `crates/package/src/booking_share.rs` | Создание, просмотр и отзыв ссылки с ограниченным набором публичных данных. |
| `itinerary-planner` | `src/itinerary_http.rs`, `crates/package/src/lib.rs`, `crates/package/src/itinerary.rs`, `src/booking_checkout_http.rs` | Расчёт ночей и расписания, чтение плана, заданного сотрудником, со временем и состояниями пунктов. Пустой план возвращает `managed=false`, чтобы iOS запросила расчётный маршрут. |
| `care-requests` | `src/care_http.rs`, `crates/package/src/care.rs` | Создание, просмотр и обработка заявок с отдельным доступом сотрудников. |
| `booking-email` | `src/client_delivery.rs`, `src/client_delivery/contact.rs`, `src/contact_delivery.rs` | Подтверждения, рассылка статусов, очередь и повторы. Для проверки у получателя нужен тестовый отправитель. |
| `booking-email-logo`, `booking-email-avatar` | `src/storefront_assets.rs` | Есть выдача `/api/package/email-brand/logo.png`. Отдельная выдача аватара в исходном `index.ts` не зарегистрирована. |
| `telegram-bridge` | `src/client_integrations_http/telegram.rs` и его подмодули | Однократная привязка, webhook, Mini App, согласия, оформление и уведомления. Требуется отдельный бот. |

## Перелёты, отели и расчёт цены

| Исходный файл | Rust | Что реализовано и что осталось |
|---|---|---|
| `aviasales-data` | `src/aviasales_http.rs`, `crates/flight/src/aviasales.rs` | Поиск и нормализация данных Aviasales, выбор предложений для расчёта. |
| `ignav-flights` | `src/flight_search_http.rs`, `crates/flight/src/ignav.rs` | Поиск, обработка ответа провайдера и контроль параллельных запросов. Отдельно требуется проверить сценарий ручного подбора сотрудником. |
| `flight-cache`, `flight-detail` | `src/flight_search_http.rs`, `flight_catalog_http.rs`, `flight_http.rs`, `crates/flight/src/search_cache.rs` | Кэш поиска, блокировки и календарь, поиск подробностей рейса. Необходимо проверить наличие рабочих таблиц и лимиты внешних запросов. |
| `curated-flights` | `src/flight_admin.rs`, `crates/flight/src/ignav/curation.rs`, `src/flight_catalog_http.rs` | Служебный подбор, список, публикация и снятие с публикации. Публичные рекомендации и подтверждение выбора отделены от служебного поиска. |
| `storefront` | `src/storefront_assets.rs`, `src/flight_catalog_http.rs`, `src/storefront_packages_http.rs` | Универсальные ссылки, публикации перелётов, списки пакетов и снимки на основе существующего реестра. |
| `generator-components`, `hotel-costs`, `hotel-pricing-sources`, `room-categories` | `src/hotel_http.rs`, `crates/hotel/src/lib.rs`, `src/quote_http.rs` | Основной отель, серверная стоимость, источники цен и категории номеров. Проверка и обновление цен на стороне внешних поставщиков требуют отдельного запуска. |
| `hotel-localization` | `crates/hotel/src/nuitee.rs`, `src/hotel_http/nuitee.rs` | Выбор языка и чтение существующих переводов. Полноту словаря удобств, транслитерацию узбекского текста и перевод новых описаний нужно сверить отдельно. |
| `nuitee-hotels` | `src/hotel_http/nuitee.rs`, `crates/hotel/src/nuitee.rs`, `src/nuitee_quote_http.rs` | Каталог, карточки, отзывы, тарифы и подбор номеров из проверяемого кэша. Нужна отдельная проверка обновления каталога, свежих тарифов и предварительного подтверждения у поставщика. |
| `package-search`, `pricing` | `src/quote_http.rs`, `src/package_http.rs`, `crates/package/src/quote_flights.rs`, `crates/pricing/src/lib.rs` | Выбор перелётов, в том числе смешанных, проживания, расчёт предложения и предварительной цены витрины. Для справочных оценок в `src/client_package_http.rs` выделен путь `/api/package/estimate`. Доступность тарифа на момент продажи проверяется отдельно. |
| `quote-audit` | `crates/pricing/src/seal.rs`, `src/quote_gateway_http.rs`, `src/client_booking_http.rs` | Создание и проверка защищённого снимка цены. Рабочий ключ в проект и архив не включается. |
| `package-schedule` | `src/client_runtime.rs`, `src/flight_retention.rs`, `src/hotel_report.rs`, `src/client_delivery.rs` | Один триггер для клиента. Мониторинг, снятие истёкших предложений, отчёты, доставка, повторы Telegram и очистка вложений. Импорт отелей выполняется в другом профиле. |

Файлы `admin.ts`, `flight-options.ts`, `fx.ts`, `hotel-fallback.ts`, `primary-hotels.ts`, `server-flight-bots.ts` и `types.ts` пусты. Восстановить из них дополнительные функции невозможно.

## Дополнительные функции из клиентского контракта

В коде Rust также реализованы сохранённые предложения, оформление гостем, запросы документов и оплаты, предварительный расчёт возврата, чат, управление устройствами, уведомления и Telegram Mini App. В старом архиве Package Engine есть только часть исходников общего сервера. Карта выше не подтверждает перенос всего веб-сайта или всех его служебных операций.

[Методика проверки](IOS_REVIEW_RU.md) и [условия запуска](CLIENT_RELEASE_RU.md).
