# Block 02 — Rust Foundation & Deployment / Foundation Completion 1.0

## База обновления

Кумулятивный Stage 06 + Build Fix 05 + Build Fix 07. Сохраняется Stage 06, чтобы не откатывать существующие Identity, Flight, Hotel, Package и Pricing. CI Performance 1.0 и защищённые GitHub workflows не меняются. Обновление — delta schema 1, base_stage=06, target_stage=06. Файл Cargo.lock, если уже есть на main, не перезаписывается. Подтверждения установки Fix 07 в реальном GitHub не получено; необходима конфигурация с датой 2026-07-08 (проверяется до компиляции). Если hash исходных файлов отличается, установщик обязан остановиться без изменений.

## Реализация

1. Нативный Rust health сохраняет прежние поля и добавляет `revision` — SHA Git-коммита, доступный на этапе компиляции; вне GitHub значение `local`. Обе локальные HTTP suites требуют точного stage, revision, языка Rust и productionReady=false перед проверкой контрактов. Сборка предыдущего коммита не проходит readiness.
2. `release_foundation.py` вызывается существующим quality gate: preflight согласованности STAGE/Rust/config, запрет реальных локальных dotenv-файлов, удаление старого `build/` (не `target/` и не кешей), проверка видимых файлов пакета и заголовков WASM, SHA-256 для файлов, Cargo.lock, wrangler.json до и после обеих HTTP suites. Скрытые сгенерированные файлы внутри build удаляются перед тестами, потому что текущий upload-artifact@v4 не включает их. Если они нужны для работы, реальный HTTP gate обнаружит это. Не удаляются исходники или пользовательские данные. Это контроль локального проверенного пакета, не криптографическая подпись и не независимая проверка на стороне Cloudflare.
3. `local_runtime.py`: общий запуск workerd, отдельные временные home/state, переменные окружения по allowlist, динамический порт loopback, запрет внешних HTTP redirects/proxies для тестового клиента, readiness по точному релизу, лог при ошибке, остановка process group. Обе прежние suites сохранены; реальные запросы к поставщикам не добавлены. Изоляция тестов не является сетевой песочницей ОС.
4. Все прежние quality gates сохранены: route parity, SQLite, Rust fmt/check/test/clippy (native и wasm), Wrangler dry-run, два реальных локальных HTTP suites. PYTHONOPTIMIZE отключается, чтобы asserts не пропускались. Новый suite foundation включён в CI. Не изменяются workflow с токенами Cloudflare и защищённый установщик.

## Правила реконструкции

- Единый Kepler Backend (Rust/workers-rs) для kepler-ios Client и lattice-mobile Business. Критическая бизнес-логика только на сервере, интерфейсы и нативные/офлайн функции iOS — в Swift.
- Сохранять API, идентификаторы, данные, денежные правила, авторизацию, действующие функции. Не дублировать готовые движки и не выдавать заглушки за реализацию. Неперенесённые операции остаются явно недоступными до миграции.
- Каждый блок: реализация, тесты, проверяемый отчёт, один ZIP для автоматического применения. Защита workflows и production не ослабляется. Целевое время CI/deploy до 180 секунд после прогрева кеша; внешний SLA не гарантирован.
- До Stage 12 не переключать production, не отключать legacy и не трогать production D1/R2/secrets. Проверять совместимость и реальные внешние интеграции перед принятием.

## Проверка

- 648/648 файлов исходных Backend Client и Business совпали по путям, размеру и SHA-256 с frozen source inventory (106 Client + 542 Business). Третий архив Journey additions из Stage 01 в данном наборе отсутствует, не перепроверен.
- 107 исходных Python/SQLite unit-тестов и 19 новых regression-тестов foundation прошли. Новые тесты проверяют preflight, дату, stage, production guard, dotenv, изменения пакета, lock, повреждённый WASM, скрытые файлы, symlink, среду, health, HTTP redirect, порт и остановку процессов. Synthetic process/HTTP tests проверяют инфраструктуру, не заменяют Cloudflare runtime.
- 121 fixture / 484 статических сравнений маршрутов; обе SQLite smoke seed базы прошли.
- Предыдущий лог 134450949323 подтверждает компиляцию Rust/WASM, Clippy и 35 native tests, но не HTTP gates (старая runtime compatibility date). Этот результат не переносится автоматически на новый код.
- Текущая среда не имеет rustc/cargo, Wrangler/workerd и credentials; новая Rust-компиляция, настоящие HTTP suites, публикация Cloudflare и время полного деплоя не измерены. Block 02 — кандидат на приёмку; принят только после зелёного CI и проверки опубликованного preview. ProductionReady=false.

## Установка

Загрузить только ZIP обновления в корень main после Fix 07. Ничего вручную не распаковывать. Установщик проверяет базовые SHA-256 и атомарно применяет delta; прежний workflow Performance 1.0 выполняет тесты и публикует проверенный preview. При отказе по base hash нужен актуальный снимок main, а не обход проверки.
