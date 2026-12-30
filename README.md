# Kepler Backend · iOS 2.1

Клиентский API написан на Rust и собирается в WebAssembly без исходников iOS. Внешний адрес остаётся прежним. Общий Worker сохраняет обработчики сайта и iumrah Business.

## Рабочая версия

- `deploy/kepler-client-release.mjs` передаёт разрешённые мобильные запросы в Rust. Заголовок `X-Iumrah-Client: ios-rust-2.1` выбирает обработчик. Проверка доступа по-прежнему обязательна.
- Для проверки клиента откройте [состояние API](https://iumrah-backend.helloiumrah.workers.dev/__kepler/customer/health). Ожидаются `ok=true`, `schema=true`, `scope=rust-client`, `release=ios-rust-2.1` и 131 маршрут. У [регистрации Business](https://iumrah-backend.helloiumrah.workers.dev/__kepler/business-onboarding/health) проверьте `ok=true` и `schemaReady=true`.
- Планировщик `ios-only-v1` обрабатывает чеки с префиксом `ios-` и очередь удаления медиа. Общие задания остаются у основного Worker.
- В GitHub Actions задача **Sync iOS Rust 2.1** проверяет рабочий API и синхронизирует исходники с `main`. Публикация выполняется отдельно через `deploy-iumrah-backend.yml`. Установочный архив 2.0 загружать повторно не нужно.
- Клиентский архив `iumrah-beta-update-client-2.1.zip` предназначен для корня `kepler-ios`. Его обрабатывает `apply-beta-update.yml`.

<details>
<summary>Архив от 30 декабря 2026 года. Инструкция и состояние на этапе проверки 2.0</summary>

Сведения ниже относятся к старой сборке. Файлы установки и публикации с тех пор заменены.

# Kepler Backend · клиент iumrah 2.0

Клиентский API собирается из Rust в WebAssembly. Для сборки не нужен репозиторий iOS, папка cleanup или исходный TypeScript. Три режима одного бинарного файла запускаются по отдельности. Основной обслуживает клиентов, второй обслуживает сотрудников Package Engine, третий импортирует отели. Веб-сайт и центральный сервер iumrah Business остаются на своём адресе.

## Установка из GitHub

1. В корень ветки `main` репозитория `kepler-backend` загрузите `kepler-backend-ios-rust-2.0.zip`. В `.github/workflows/` положите `install-ios-rust-2.0.yml`. Предыдущие архивы 1.0 и 1.1 для этого не нужны. Не меняйте имена. Шаблоны `kepler-backend-update-*` и `kepler-backend-stage-*` принадлежат другому процессу с автоматической публикацией.
2. В Actions выберите **Install iumrah iOS Rust 2.0** и запустите **Run workflow** для main. Параметр `create_review_branch` включён по умолчанию. Нужны права записи ветки. Если файлы расходятся с проверенным снимком, установка остановится до перезаписи.
3. После проверок скачайте артефакт `iumrah-client-worker` на странице запуска. Ветка `review/ios-rust-…` содержит распакованные исходники. Сравните её с main и перенесите в основную ветку после проверки. YAML не переключает трафик, не изменяет ресурсы Cloudflare и не устанавливает изменения в iOS.
4. Для iOS нужен только отдельный `iumrah-beta-update-client-2.0.zip`. В корне `kepler-ios` его подхватит существующий `apply-beta-update.yml`. Серверные задания в iOS запускать не нужно.

Основа обновления — backend `d7bbf3d2f96a2f7f760eb6c21307627e2fb11983` и iOS `34b5b045c5bb6150377cb28859be0149d4a0e609`. В комплект входят замены исходников и контрольные суммы. Установщик удаляет проверенную копию `src/referral_http.rs`. Исторические суммы и миграции в старых базах сохранены.

## Эксплуатация

- [Проверки, ресурсы, переключение и откат](docs/CLIENT_RELEASE_RU.md)
- [Маршруты iOS](docs/IOS_ROUTES_RU.md) и [полный перечень](contracts/ios-client.tsv)
- [Устройство бронирования и тесты](docs/IOS_REVIEW_RU.md)
- [Сопоставление с Package Engine](docs/IOS_MODULES_RU.md)
- [Отели и рейсы](docs/IOS_INVENTORY_RU.md)
- [Снимок Cloudflare до изменений](docs/CLOUDFLARE_RU.md)

Текущий workflow `deploy-iumrah-backend.yml` публикует общую сборку Business с прежним сервером. Он не активирует новый клиентский режим. Итоговые настройки публикации потребуют отдельной проверки на тестовых ресурсах. Сохраните архив прежнего сервера для сверки и восстановления.

</details>
