# Kepler Backend — Stage 01 baseline

Аудиторский пакет начала миграции, **не готовый Rust Worker и не production deploy**.

Источник истины: Business snapshot `lattice-mobile-main.zip`, entrypoint `Backend/IumrahBackend/src/index.js`. В нём 542 файла Backend, 66 SQL-файлов, 111 файлов в тестовых каталогах; 47 core/app/api route.js. Реальный импорт пакетов идёт из `IumrahBackend/package-engine`, а не `IumrahBackend/src/package-engine`. Из 40 одноимённых файлов двух копий только 23 совпадают побайтно. Из 42 общих файлов с iOS PackageEngine совпадают 19. Нельзя слепо объединять копии. Серверные дополнения Block 14 Completion — отдельный источник требований, не подтверждённый production.

- `contracts/source-archives.json` и `source-files.json`: SHA-256 и размеры трёх исходных архивов и 663 серверных файлов (без содержимого).
- `contracts/router-fixtures.json`: 121 контрольных путей, полученных вызовом оригинального resolveBackendRoute и трёх связанных проверок. Это эталон классификации маршрутов, НЕ доказательство наличия endpoint или полного HTTP/JSON-контракта.
- `contracts/baseline-test-results.json`: 480 проверок штатного npm run check, все прошли; production не затрагивался.
- `contracts/production-binding-contract.json`: имена привязок из render-config.mjs; реальные UUID и секреты не сохранены.
- `docs/MASTER_PLAN_RU.md`: план 12 этапов.
- `scripts/verify-source.py`: проверка SHA-256 архивов и файлов (Python 3.9+).

Проверка: `python3 scripts/verify-source.py /path/to/archives`.

Ограничения: текущая среда не содержит rustc/cargo; Rust-код не написан и не собран. Полное замораживание HTTP-контрактов, действующей production схемы, реального deployment ID, интеграций и прав требуется продолжить. Browser, Images, AI, Workflows и JS assets требуют отдельных compatibility spikes; автоматически не заменять их и не удалять внешние сервисы. Публичный GitHub не обеспечивает конфиденциальность алгоритмов. Этот пакет не содержит исходников legacy, персональных данных, ключей или production UUID.
