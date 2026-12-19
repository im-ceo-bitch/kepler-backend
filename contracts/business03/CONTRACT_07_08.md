# Business · передача 07–08 · локальная сборка

Не переключать AppConfig.swift или EndpointConfig.json. Проверка по снимку Business с наложенными Foundation и Operator 04. Актуальные строки APIClient.swift могут отличаться от исходного client-inventory.csv. В этой версии действуют ограничения CONTRACT_01 по входу. Область действия — отдельная база исторического superadmin. Не подключать организации и не смешивать с данными разных операторов.

## APIClient.swift и AdminModels.swift

Каждый маршрут под /api/admin/hotels/ требует действующие cookie iumrah_staff_session и X-Iumrah-Business-Session одного сотрудника. Даты ISO UTC, курсоры строковые. Нет разрешения на межсайтовые запросы. После 401 нужна повторная авторизация. Ошибки имеют ok=false и error. В preview без локальных параметров ответ 503.

- GET chats возвращает ok и threads, до 300 диалогов, группировка по связанным поездкам. conversationID для аккаунта имеет вид care-pilgrim:12. Поле pilgrimID может отсутствовать. Сохранить bookingID при отсутствии conversationID.
- GET chats/{booking}/messages?after=0 начинает загрузку. Использовать nextCursor и scopeVersion как after и scope следующего запроса. Страницы по 200 записей. При reset заменить снимок. Без after старый режим возвращает до 500 записей. В messages сохраняются bookingID исходной поездки, id, body, createdAt, senderType, readByStaff. senderName и вложения допускают null. GET chats/{booking} — альтернативный вход.
- POST chats/{booking}/messages принимает JSON {"body":"Тест","clientMessageID":"local-001"}. Требуется стабильный клиентский ID. Длина текста до 4000 символов. 201 при записи, 200 при повторе с тем же текстом, 409 при конфликте. Возвращает ok и message.
- POST chats/{booking}/read?through=1&scope=booking-v1 отмечает прочитанное до курсора включительно. Использовать фактический scopeVersion. 409 требует обновить снимок. Без through действует старый режим отметки всего диалога.
- POST chats/{booking}/attachments принимает JPEG до 12 000 000 байт, 201 и message. GET chats/{booking}/media/{id} возвращает приватные байты. Сохранять оба заголовка при загрузке только с доверенного хоста. Не повторять POST автоматически после тайм-аута. Перед реальным использованием нужны декодирование, очистка метаданных, оптимизация и сверка бесхозных объектов R2. Локально проверяются границы JPEG и размер.
- POST push/devices принимает deviceToken, environment development или production и soundMode system или iumrah. Это метка для настройки звука. Устройство сохраняется отключённым. GET push/status возвращает configured=false и число включённых регистраций. POST push/test возвращает 503. Уведомления не отправляются.
- Служебный POST /internal/kepler/v1/status подписывается maintenance согласно CONTRACT_05_06. Только со стороны сервера. Проверяет чтение трёх D1 и двух R2, свежесть tick и число задач review, overdue и held. ok не означает готовность запустить production.

## Передача в Business

Проверить переходы между двумя поездками одного клиента, сброс версии, отзыв устройства, загрузку фото и повтор запроса при потере связи. Ручные сценарии iPhone, iPad и Catalyst не пройдены. Бизнес-расчёты Swift надо сверить с серверными предложениями 04. Независимо от интерфейса только сервер может подтверждать стоимость и оплату. Не переносить серверные ключи в Business.

В архиве для ревью отдельно лежит identity-review.patch. Он меняет только scripts/verify_root_identity.py на тестовой копии без старого сервера. Путь KEPLER_BACKEND_ROOT должен вести к проверяемой версии Kepler. Это проверка исходников и темы APNs, доставка не подтверждается. Никаких изменений TestFlight или общего CI. Этот файл не является патчем удаления.
