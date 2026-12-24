# Business Personal Sessions — 24.12.2026

Обновление только к ранее подтверждённому коду auth-isolation (Dec 23).
Компаньон к iumrah-business-production-01-cumulative.zip. Сначала backend.

- Новые POST маршруты /api/business/v1/auth/session, /auth/sessions, /auth/sessions/revoke, /auth/sessions/revoke-others.
- Существующий /auth/logout используется для текущего сеанса.
- Текущая личность проверяется по хешу токена, device proof, сроку, блокировке и verified email в существующей Business D1. Production router уже выделяет этот префикс.
- Список использует existing account_sessions, client_session_bindings, client_devices. Ни secret, ни token_hash не возвращаются клиенту. Текущий/основной определяются сервером. Отсутствующие метаданные пусты; secondary trust не имитируется.
- Мутация серверно повторно проверяет, что инициатор — активный primary того же аккаунта, target не текущий и не чужой. ID непрозрачный, не token hash. Учёт активности не продлевает 90-дневную абсолютную сессию.
- Лимит списка 100; при превышении возвращается 409, список не усекается молча. Восстановление primary после существующего password recovery и публичный secondary trust требуют отдельного согласованного scope.
- Не затронуты схемы, staff, client, tenant access, workflows, commercial switches.
- 5 локальных SQLite tests: `python3 tests/test_business_personal_sessions.py` из корня backend после применения. Используют существующие business_identity.sql и business10.sql. Для отдельной проверки можно указать BUSINESS_SCHEMA_DIR.
- Перед применением: `python3 scripts/verify_native_business_update.py kepler-backend-update-business-session-01.zip --root .` (имеющийся verifier; если preimage/anchor не совпадает, остановиться и объединить с текущим исходником).
- Дождаться штатной Rust/WASM компиляции и HTTP проверок, включая отказ без credentials на новых маршрутах, 2 независимых аккаунта, 2 устройства, revoke, locked, expiration. В этом окружении Rust toolchain и полный backend репозиторий отсутствуют; реальное развёртывание не выполнялось.
