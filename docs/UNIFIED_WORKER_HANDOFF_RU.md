# Handoff для iUmrah Unified Worker — только review
Текущий Rust Worker остаётся preview (PRODUCTION_READY=false). Не меняем
wrangler.json, production-ресурсы, DB, cron и URL клиентов. Патч для существующего
ручного Deploy iumrah backend добавляет handoff-артефакт ПОСЛЕ всех quality gates
и проверки SHA256, ДО любой мутации Cloudflare. Он содержит только проверенный
build/, запись SHA256, wrangler.json и STAGE, без секретов.
Для handoff без мутаций Cloudflare выбрать handoff_only=true при ручном запуске, только после согласованного окончания Rust migration. Если уже
выполняется другой блок, перенести новые шаги, вход handoff_only и guards на актуальный workflow,
а не заменять весь файл вслепую. Артефакт сам по себе не является production-релизом.
Consumer: iumrah-web/scripts/unified-review/prepare.mjs.
Production gate: parity опубликованного iOS API, Next SSR, D1/R2 schema/identity,
секреты, scheduled и HotelImportWorkflow, старые Telegram assets, rollback,
действующие URL, тесты авторизации/OAuth, booking/document/quote lifecycle.
Не менять флаг readiness ради деплоя и не удалять preview/legacy Worker.

## Установка через ZIP
Штатный распаковщик блокирует `.github/workflows/`, поэтому этот ZIP
только сохраняет документацию и `docs/unified-worker-handoff-workflow.patch`.
Workflow НЕ обновляется автоматически. Позднее, после окончания Rust migration,
проверить совместимость с текущим main и вручную применить только этот патч:
```bash
git apply --check docs/unified-worker-handoff-workflow.patch
git apply docs/unified-worker-handoff-workflow.patch
```
Если check не проходит, перенести изменения вручную, не заменять свежий workflow.
Не запускать production deployment.
