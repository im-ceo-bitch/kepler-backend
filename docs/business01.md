# Kepler Business 01.1 · локальная проверка сеансов

Только для изолированной ветки от ZIP c7ecc68549b820bd808f1774272139101a3b1557d23ff9e010bd2948e75eb892. В корне архива лежат новые и изменённые файлы. Не отправляйте архив в production. Стандартный wrangler.json не изменён, привязок к действующим базам нет.

## Воспроизведение

Rust 1.92.0, wasm32-unknown-unknown, worker-build 0.8.7, wasm-bindgen 0.2.130, Wrangler 4.107.0, Python 3.12. Команды из корня Kepler.

```sh
cargo test --workspace --locked
cargo check --workspace --target wasm32-unknown-unknown --locked
cargo clippy --workspace --all-targets --locked
cargo clippy --workspace --target wasm32-unknown-unknown --locked
rustfmt --edition 2021 --check src/business_http.rs
python3 -B -m unittest discover -s scripts -p 'test_*.py'
worker-build --release --no-opt
python3 -B scripts/smoke_business01.py
python3 -B scripts/smoke_worker.py
python3 -B scripts/smoke_identity.py
```

Пройдено 85 Rust и 393 Python теста, в том числе 341 SQL. Пройдены 69 HTTP-проверок стандартного Worker, существующий smoke_identity и отдельный сценарий Business с реальным локальным workerd и D1. Проверены вход, привязка двух устройств, повтор с потерянным ответом, смешанные токены, запрет чужого Origin, подтверждение, журнал, отзыв, повторный вход, logout, неверный и повторный код, смена пароля и отзыв прежних сеансов. Восстановление из резервной копии проверено на SQLite. Для Wrangler в этой среде Node получал список сетевых интерфейсов только с loopback, поскольку системное перечисление было недоступно. WASM собран без отдельного wasm-opt, использованы локальные wasm-bindgen и esbuild. Clippy прошёл с предупреждениями, включая 35 для kepler-backend на WASM. Форматирование нового модуля прошло. Общий cargo fmt --all -- --check выявил расхождения по репозиторию. Полный CI и нативный Swift не запускались.

## Изоляция и откат

Тестовый скрипт сам создаёт временную BOOKINGS_DB со схемой staff_recovery_state и migrations/business01.sql. Обе переменные KEPLER_IDENTITY_FIXTURE_MODE и KEPLER_BUSINESS_FIXTURE_MODE имеют значение local-fixtures-v1 только в тесте. Без второго флага остаётся прежний тестовый режим авторизации, новые маршруты отвечают 503. Не использовать эти флаги в production. Старые таблицы HotelsWorker не импортируются. До переключения нужны отдельное решение о переносе доверия и принудительном повторном входе, ограничение частоты входа, восстановление основного устройства, срок хранения событий и миграция с обезличенной старой схемы. Есть один legacy superadmin. Персональные учётные записи Business, регистрация сотрудников, серверная 2FA и привязка внешних провайдеров остаются открытыми. Права организаций, остальные операции и полная очистка Business впереди. Старая ошибка отсутствующей business_offers в тесте Node воспроизведена, исходный Business не исправлялся.

Для отката остановите локальный Worker, удалите временное окружение либо позвольте TemporaryDirectory завершить его автоматически. В отдельной ветке верните коммит обновления через git revert. Боевые данные не затрагивались. Не отключайте только один флаг на среде с действующими cookie. Перед повторным использованием стенда замените тестовый ключ сессий. Облачных изменений, привязок поставщиков, платежей или рассылки нет.
