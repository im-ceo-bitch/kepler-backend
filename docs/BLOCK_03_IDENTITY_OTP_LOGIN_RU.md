# Identity OTP Login 03 — Stage 06

## Граница блока
Перенесены четыре оригинальных маршрута POST: `/api/package/client/account/login/email/start`, `/login/email/confirm`, `/login/sms/start`, `/login/sms/confirm` (полный общий префикс `/api/package/client/account`). Исходник: `Backend/IumrahBackend/package-engine/src/client-account-security.ts`; функции `startPhoneLogin`, `confirmPhoneLogin`, `startEmailLogin`, `confirmEmailLogin`, `createEmailChallenge`, `createSMSChallenge`, `bindCurrentSession` совпадают с Client. Регистрация, активация, социальные провайдеры и primary recovery в этот блок не входят. Парольный вход и password recovery уже существуют как кандидаты Rust и не дублируются.

## Реализация
- Проверка подтвержденного email или телефона активированного аккаунта. Для старых аккаунтов — однозначный поиск по `pilgrims.phone` и привязка после OTP. Не принимается старый номер, если уже существует другая подтвержденная телефонная идентичность.
- Шесть цифр, PBKDF2-SHA256 100000, 10 минут, пять попыток, пять запросов в час по контакту, IP или аккаунту; сохранены таблицы и общий email rate-limit `verify_email`.
- Resend/DevSMS используют существующий transport, локализацию, метаданные доставки и ошибки. В preview отправка запрещена; подтверждение только на синтетических fixture-данных.
- Атомарная выдача 90-дневной сессии, привязка устройства, отзыв прежнего bearer-токена на том же устройстве, сохранение логического sessionID, метаданные Cloudflare city/region/country, `last_login_at`, события аудита. OTP не сбрасывает счетчик ошибок пароля. Невалидное устройство не расходует корректный OTP.
- Осознанные отличия от исходника: email challenge получает непрозрачный префикс `challenge-login-`, чтобы отделить вход от смены email при общем `purpose=verify_email`. Контактный обработчик не принимает такие ID. Старые email OTP, созданные JS, не принимаются Rust login; при cutover дождаться истечения старых кодов или попросить повторить запрос. Не разрешается параллельная обработка одного challenge старым и новым backend. Изменений DDL, production и workflow нет.

## Проверки
203 локальных Python/SQLite-теста пройдены (15 новых, исполняют фактические Rust SQL-константы). 484 статических сравнения 121 маршрута, проверка синтетического D1 seed, preflight и preview пройдены. Дополнены HTTP smoke в существующем CI (пока не исполнялись). Rust/WASM toolchain и Wrangler отсутствуют в среде подготовки, фактическая компиляция, runtime, отправка провайдерами и удалённый deploy не подтверждены. Stage 06 и productionReady=false сохраняются. Нужен успешный CI перед переходом к production.

## Установка
Дельта рассчитана на `kepler-backend-main 3.zip` с уже примененным `kepler-backend-update-stage-06-identity-contact-02.zip`. Загрузить следующий ZIP в корень репозитория. Хеши предыдущих файлов проверяются; workflow защищён от применения несовместимого патча.
