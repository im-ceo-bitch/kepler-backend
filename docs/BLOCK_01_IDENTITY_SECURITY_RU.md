# Block 01 — Identity & Security: candidate update

Основание: kepler-backend-main 3.zip **после** применения Identity Contact 02 и Identity OTP Login 03. Stage 06 сохранён. Не является завершением всего блока.

## Перенос
- 4 маршрута самостоятельной регистрации через email/SMS;
- 5 маршрутов активации по бронированию (пароль, email и SMS);
- 2 маршрута восстановления primary device через ранее подтверждённый контакт;
- POST /api/auth/staff/login (HMAC cookie, восстановленный пароль и проверка версии).

Источники: Business `Backend/IumrahBackend/package-engine/src/client-account-security.ts`, `booking-grants.ts`, `referral-rewards.ts`, `core/lib/staff-auth.js`, `core/lib/staff-recovery.js`, `core/app/api/auth/staff/login/route.js`. Сопоставлены с Client `Backend/PackageEngine/src/client-account-security.ts`. Исходники проверены по SHA-256 в оригинальных архивах.

Сохранены оригинальные таблицы D1, имена API, одноразовые коды 10 минут/5 попыток, PBKDF2 100000, сессия 90 дней, iumrah ID, primary device, referral attribution $100, шаблон SMS 3 для booking activation (1 для остальных OTP). В staff login — HMAC SHA256, cookie 7 дней, версия credentials и задержка 420 мс для неверного пароля.

Осознанные различия безопасности: отдельные непрозрачные префиксы OTP для регистрации, активации и восстановления; recovery привязан к текущему токену и устройству; проверка повторного использования и изменений контакта внутри транзакции; атомарное создание учётных данных, сессии и device binding; проверка trip mapping в локальной транзакции. Staff login дополнительно отклоняет cross-origin запросы и не использует fallback при недоступной таблице credentials. Старые OTP этих сценариев не переносятся: нужен новый challenge. Проверка grants и trip выполняется в разных D1, поэтому нет межбазовой транзакции. Предварительная запись provisional pilgrim может остаться при неуспешной регистрации, как и в исходной реализации; конкурентная обработка требует HTTP/нагрузочной проверки.

## Проверка
226 локальных Python/SQLite-тестов, в том числе 23 новых, плюс 484 статических проверки маршрутов. SQL проверен на локальной SQLite, не на удалённом D1. Добавлены HTTP smoke-сценарии для существующего CI, Rust unit test подписи staff token. Компиляция Rust/WASM и HTTP smoke не запущены: cargo/rustc/wrangler отсутствуют, загрузка Rust недоступна. Реальные провайдеры не вызываются; production не переключается. YAML, схема production и остальные движки не изменены.

## Незавершённая часть блока
Apple/Google OAuth (проверка подписи, nonce и replay, link, sign-in, sensitive authorize), staff recovery start/confirm, web account registration/login/recovery/social routes, booking-session и отдельные booking phone verification routes, public identity resolver/отдельные права. Wallet и Friends dashboard/settlement относятся также к следующим доменным блокам. Для booking phone verification требуется проверить возможность смены login contact по одному booking token в исходном API; нельзя включать небезопасный перенос без проверки. Нельзя объявлять Identity & Security полностью мигрированным до полного parity и запуска WASM/HTTP. Деплой только preview.
