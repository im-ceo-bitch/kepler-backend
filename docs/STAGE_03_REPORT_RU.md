# Kepler Backend — Stages 02–03, кандидат

## Основание и состояние

Точный предыдущий архив Stage 02 и канонический Business-backend повторно проверены. Целевой runtime — только Rust (Cloudflare WASM и автоматически генерируемый SDK loader). Существующая инфраструктура не изменена. Stage 02 подготовлен, но не принят: Rust toolchain и workerd недоступны в среде, загрузка toolchain не удалась (DNS). Stage 03 реализован частично; ниже фактический объём, а не обещание полной миграции.

## Перенесённый код

- `crates/identity`: SHA-256 hex для legacy bearer token, PBKDF2-HMAC-SHA256 с UTF-8 солью и legacy base64url, HMAC-pepper + PBKDF2 для восстановленного staff password, проверка HMAC-подписи staff token до десериализации, обязательные claims и срок, проверка версии пароля из D1. Парольные функции пока не вызываются публичным login endpoint. Никаких собственных криптографических алгоритмов, реальных ключей или пользовательских данных.
- `src/storage.rs`: типизированные адаптеры `HOTELS_DB`, `BOOKINGS_DB`, `FLIGHTS_DB`, `HOTELS_MEDIA`, `PASSPORTS`; чтение и отзыв сессии с параметризованным SQL, атомарный UPDATE RETURNING, повторная проверка сессии при чтении профиля; внутреннее устройство/сессия/владелец/отзыв/secret-hash proof. R2 пока только доступ к binding: операции над документами и их ACL относятся к Stage 07. Нет изменения таблиц production.
- `src/identity_http.rs`: восемь точных путей в изолированном режиме локальных fixtures, соответствующие методам GET/POST. Hosted preview не получает эту конфигурацию и отвечает 503. Проверка происхождения cookie-logout, no-store, ограничение длины credential, cookie с Secure/HttpOnly/SameSite=Lax. Ошибки БД fail closed без внутренних исключений в ответе.

| Путь | Метод | Статус |
|---|---|---|
| `/api/package/client/account/session` | GET | Rust fixture implementation |
| `/api/package/client/account/logout` | POST | Rust fixture implementation |
| `/api/catalog/hotels/client/account/session` | GET | Rust fixture implementation |
| `/api/catalog/hotels/client/account/logout` | POST | Rust fixture implementation |
| `/api/account/session` | GET | Rust fixture implementation |
| `/api/account/logout` | POST | Rust fixture implementation |
| `/api/auth/staff/session` | GET | Rust fixture implementation |
| `/api/auth/staff/logout` | POST | Rust fixture implementation |

Все остальные операции fail closed. В точном canonical `handleClientAccountSecurity` 44 литеральных account paths; из них 2 реализованы в fixture mode, 42 не перенесены. Отдельные динамические и web/hotel маршруты не входят в этот счёт. Инвентаризация: `contracts/identity-route-inventory.json`.

## Источники совместимости

`Backend/IumrahBackend/package-engine/src/client-account-security.ts`, `public-identity.ts`; `Backend/IumrahBackend/core/lib/staff-auth.js`, `staff-recovery.js`, web account session/logout; `Backend/HotelsWorker/src/index.js`; `Backend/IumrahBackend/schema/bootstrap-v21.json`. Схемы fixture-таблиц скопированы из канонического bootstrap без production-строк и ресурсных UUID. Профиль различает legacy hotel/displayName и package displayName. Усиленные границы (ограничение bearer, отказ при отсутствии staff schema, проверка Origin cookie logout, отказ при ошибке записи) намеренно консервативны; не объявлять полный байтовый паритет. Старый staff logout очищает cookie, не отзывает stateless HMAC token на сервере; это ограничение legacy, которое нужно устранить при полной миграции. Существующие cookies, IDs, хеши не перегенерируются.

## Проверки выполнены здесь

- 3 исходных архива, 663 записи SHA-256.
- 121 маршрут / 484 статических сравнения Python (не исполнение Rust).
- 18/18 тестов ZIP, 18/18 тестов SQLite на фактических SQL-константах Rust и исходных таблицах (не Cloudflare D1 execution).
- 4/4 синтетических криптографических вектора сверены через Node WebCrypto и Python hashlib/hmac (не Rust execution).
- Python AST, JSON, TOML, YAML, shell syntax, exact preview config.
- Rust compilation, Cargo tests, clippy, WASM build, actual workerd HTTP and D1 fixtures: NOT RUN. Настроены для CI, не считались успешными. Нет Cargo.lock без реальной резолюции зависимостей.
- Никаких production-вызовов, изменений данных, deployed Worker или secrets.

## Что осталось для принятия Stage 03

Полный вход паролем с безопасной выдачей/ротацией токенов и блокировкой, регистрация и активация (включая guest booking), email/SMS OTP и восстановление, Apple/Google: реальная проверка RS256, trusted issuer/JWKS, audience, nonce, replay, linking/unlinking, проверка телефона/email, password change, trusted/primary device lifecycle, security audit, отзыв всех сессий, staff login/recovery и серверный отзыв staff tokens, полная ACL-матрица, публичная identity card, остальные account routes и клиентские совместимые ответы. Нужны Rust runtime tests, локальный D1/workerd, проверка актуальной production-схемы без данных в репозитории, отрицательные межаккаунтные сценарии. До этого не считать этап завершённым и не подключать его к настоящим аккаунтам.

## Поставка

Полный snapshot Stage 02 + 03 candidate. Старый Stage 02 manifest — историческая контрольная точка, новый манифест описывает текущий архив. Это не автоматический delta: новые доверенные QA-скрипты и изменение зависимостей требуют прямого reviewed commit. Старый production deploy остаётся как есть. Investor Demo/Sandbox не добавлялись.
