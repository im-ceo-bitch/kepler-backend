// Keep amounts, comparisons and status wording deterministic. Never interpolate
// supplier text, model commentary or a hotel name into a price explanation.
const copy = {
  ru: {
    origin: 'Из какого города Узбекистана Вы хотите вылететь?',
    dates: 'На какие даты планируете вылет и возвращение? Вылет возможен с завтрашнего дня, поездка — от 1 до 30 ночей.',
    party: 'Сколько взрослых, детей и младенцев поедет? В одном запросе можно указать до 9 человек.',
    rooms: 'Сколько номеров Вам нужно? В одном номере можно разместить до пяти взрослых.',
    route: 'Вы хотите посетить только Мекку или оба города? Если оба, укажите, с какого начнём.',
    split: 'Сколько ночей оставим на Медину? Для Мекки нужна хотя бы одна ночь.',
    access: 'В данных отелей недостаточно сведений, чтобы проверить пеший маршрут или доступность номера. Хотите уточнить это у команды?',
    stale: 'Срок действия данных истёк. Сверить цены и варианты заново?',
    unavailable: 'Не удалось получить данные от Kepler. Повторить поиск с теми же условиями?',
    partial: 'Получена только часть данных. Общую стоимость пока рассчитать нельзя. Бронирование недоступно.',
    empty: 'На эти даты подходящих вариантов не нашлось. Проверить соседние даты?',
    direct: 'Прямых рейсов под Ваши условия не нашлось. Рассмотреть варианты с пересадкой?',
    capacity: 'Не нашлось подходящего варианта для всей группы. Изменить количество номеров?',
    hotel: 'Подходящих отелей с такими условиями не нашлось. Расширить поиск?',
    ready: 'Сначала показываю варианты с меньшей общей стоимостью. В оценку Kepler включены сборы. Наличие ещё не подтверждено.',
    overBudget: 'Самый доступный из найденных вариантов превышает бюджет всей группы на {gap}. Проверить другие даты?',
    train: 'Учтена примерная стоимость поездки на «Харамайн» в экономклассе. Билеты не оформлены.'
  },
  en: {
    origin: 'Which city in Uzbekistan would you like to fly from?',
    dates: 'When would you like to fly out and return? Departures start tomorrow, with stays of 1 to 30 nights.',
    party: 'How many adults, children and infants are travelling? You can search for up to 9 people.',
    rooms: 'How many rooms do you need? Each room can accommodate up to five adults.',
    route: 'Would you like to visit Makkah only, Makkah first, or Madinah first?',
    split: 'How many nights would you like in Madinah? Please leave at least one night for Makkah.',
    access: 'The hotel data is insufficient to verify walking distances or room accessibility. Would you like to check with the team?',
    stale: 'The data has expired. Shall I check the options and prices again?',
    unavailable: 'I couldn’t reach Kepler. Try the same search again?',
    partial: 'Some details are missing. I can’t calculate a total yet. Booking is unavailable.',
    empty: 'No options matched these dates. Try nearby dates?',
    direct: 'No direct flights matched your request. Would you consider a connection?',
    capacity: 'No option fits the whole group. Would you like to change the number of rooms?',
    hotel: 'No hotels matched these preferences. Would you like to broaden the search?',
    ready: 'The lowest totals appear first. Kepler estimates include fees. Availability is still unconfirmed.',
    overBudget: 'The lowest total I found is {gap} over the budget for your whole group. Try other dates?',
    train: 'The estimate includes Haramain economy class. No tickets have been issued.'
  },
  uz: {
    origin: 'O‘zbekistonning qaysi shahridan uchmoqchisiz?',
    dates: 'Qaysi sanalarda uchib ketish va qaytishni rejalashtiryapsiz? Ertadan boshlab 1–30 kechalik safarni tanlashingiz mumkin.',
    party: 'Nechta katta yoshli kishi, bola va chaqaloq boradi? Bir so‘rovda 9 kishigacha ko‘rsatish mumkin.',
    rooms: 'Sizga nechta xona kerak? Bir xonaga besh nafargacha katta yoshli kishi joylashishi mumkin.',
    route: 'Faqat Makkaga borasizmi yoki ikkala shahargami? Ikkalasiga ham borsangiz, avval qaysi shaharga borishingizni yozing.',
    split: 'Madinada necha kecha qolmoqchisiz? Makka uchun kamida bir kecha qoldiring.',
    access: 'Piyoda yurish masofasi yoki xonaning qulayligini tekshirish uchun ma’lumot yetarli emas. Buni jamoamiz bilan aniqlashtirmoqchimisiz?',
    stale: 'Ma’lumotlar eskirgan. Variantlar va narxlarni qayta tekshiraymi?',
    unavailable: 'Kepler’dan ma’lumot olib bo‘lmadi. Shu shartlar bilan yana qidiraymi?',
    partial: 'Ma’lumotlarning faqat bir qismi olindi. Hozircha umumiy narxni hisoblash va band qilish imkoni yo‘q.',
    empty: 'Bu sanalarga mos variant topilmadi. Yaqin sanalarni tekshiraymi?',
    direct: 'Talablaringizga mos to‘g‘ridan to‘g‘ri reys topilmadi. Boshqa samolyotga o‘tish kerak bo‘lgan reyslarni ham ko‘raymi?',
    capacity: 'Butun guruhga mos variant topilmadi. Xonalar sonini o‘zgartiramizmi?',
    hotel: 'Talablaringizga mos mehmonxona topilmadi. Qidiruvni kengaytiraymi?',
    ready: 'Avval umumiy narxi pastroq variantlar ko‘rsatilgan. Kepler hisobiga yig‘imlar ham kiritilgan. Bo‘sh joylar hali tasdiqlanmagan.',
    overBudget: 'Topilgan eng arzon variant guruhning umumiy byudjetidan {gap} ga qimmat. Boshqa sanalarni tekshiraymi?',
    train: 'Hisobga «Haramayn» poyezdining ekonom klassi uchun taxminiy narx kiritilgan. Chiptalar rasmiylashtirilmagan.'
  },
  'uz-cyrl': {
    origin: 'Ўзбекистоннинг қайси шаҳридан учмоқчисиз?',
    dates: 'Қайси саналарда учиб кетиш ва қайтишни режалаштиряпсиз? Эртадан бошлаб 1–30 кечалик сафарни танлашингиз мумкин.',
    party: 'Нечта катта ёшли киши, бола ва чақалоқ боради? Бир сўровда 9 кишигача кўрсатиш мумкин.',
    rooms: 'Сизга нечта хона керак? Бир хонага беш нафаргача катта ёшли киши жойлашиши мумкин.',
    route: 'Фақат Маккага борасизми ёки иккала шаҳаргами? Иккаласига ҳам борсангиз, аввал қайси шаҳарга боришингизни ёзинг.',
    split: 'Мадинада неча кеча қолмоқчисиз? Макка учун камида бир кеча қолдиринг.',
    access: 'Пиёда юриш масофаси ёки хонанинг қулайлигини текшириш учун маълумот етарли эмас. Буни жамоамиз билан аниқлаштирмоқчимисиз?',
    stale: 'Маълумотлар эскирган. Вариантлар ва нархларни қайта текширайми?',
    unavailable: 'Kepler’дан маълумот олиб бўлмади. Шу шартлар билан яна қидирайми?',
    partial: 'Маълумотларнинг фақат бир қисми олинди. Ҳозирча умумий нархни ҳисоблаш ва банд қилиш имкони йўқ.',
    empty: 'Бу саналарга мос вариант топилмади. Яқин саналарни текширайми?',
    direct: 'Талабларингизга мос тўғридан тўғри рейс топилмади. Бошқа самолётга ўтиш керак бўлган рейсларни ҳам кўрайми?',
    capacity: 'Бутун гуруҳга мос вариант топилмади. Хоналар сонини ўзгартирамизми?',
    hotel: 'Талабларингизга мос меҳмонхона топилмади. Қидирувни кенгайтирайми?',
    ready: 'Аввал умумий нархи пастроқ вариантлар кўрсатилган. Kepler ҳисобига йиғимлар ҳам киритилган. Бўш жойлар ҳали тасдиқланмаган.',
    overBudget: 'Топилган энг арзон вариант гуруҳнинг умумий бюджетидан {gap} га қиммат. Бошқа саналарни текширайми?',
    train: 'Ҳисобга «Ҳарамайн» поездининг эконом класси учун тахминий нарх киритилган. Чипталар расмийлаштирилмаган.'
  },
  ar: {
    origin: 'من أي مدينة في أوزبكستان تود السفر؟',
    dates: 'ما تاريخا الذهاب والعودة؟ يمكنك السفر ابتداءً من الغد والإقامة من ليلة واحدة إلى ٣٠ ليلة.',
    party: 'كم عدد البالغين والأطفال والرضّع؟ يمكنك البحث لتسعة أشخاص كحد أقصى.',
    rooms: 'كم غرفة تحتاج؟ يمكن أن يقيم في الغرفة الواحدة خمسة بالغين كحد أقصى.',
    route: 'هل ترغب في زيارة مكة فقط أم المدينتين؟ إذا اخترت المدينتين، حدّد أيّهما تود زيارتها أولًا.',
    split: 'كم ليلة تود قضاءها في المدينة المنوّرة؟ خصّص ليلة واحدة على الأقل لمكة.',
    access: 'لا تكفي بيانات الفندق للتحقق من مسافة المشي أو ملاءمة الغرفة لذوي الإعاقة. هل ترغب في الاستفسار من فريقنا؟',
    stale: 'انتهت صلاحية البيانات. هل أتحقق من الخيارات والأسعار مجددًا؟',
    unavailable: 'تعذّر الحصول على بيانات Kepler. هل أعيد البحث بالشروط نفسها؟',
    partial: 'وصل جزء من البيانات فقط. يتعذّر حاليًا حساب الإجمالي أو إتمام الحجز.',
    empty: 'لم أجد خيارات تناسب هذه التواريخ. هل أبحث في تواريخ قريبة؟',
    direct: 'لم أجد رحلات مباشرة تناسب طلبك. هل تود الاطّلاع على رحلات مع توقّف؟',
    capacity: 'لم أجد خيارًا يتّسع للمجموعة بأكملها. هل نغيّر عدد الغرف؟',
    hotel: 'لم أجد فنادق تناسب هذه الشروط. هل أوسّع نطاق البحث؟',
    ready: 'الخيارات مرتّبة حسب التكلفة الإجمالية من الأقل إلى الأعلى. تشمل تقديرات Kepler الرسوم، والتوافر لم يتأكد بعد.',
    overBudget: 'أقل تكلفة وجدتها تتجاوز ميزانية المجموعة بأكملها بمقدار {gap}. هل أبحث في تواريخ أخرى؟',
    train: 'يشمل التقدير الدرجة الاقتصادية في قطار الحرمين. لم تُصدَر أي تذاكر.'
  },
  tr: {
    origin: 'Özbekistan’ın hangi şehrinden uçmak istersiniz?',
    dates: 'Gidiş ve dönüş tarihlerinizi paylaşır mısınız? En erken yarın yola çıkabilir, 1–30 gece konaklayabilirsiniz.',
    party: 'Kaç yetişkin, çocuk ve bebek seyahat edecek? Bir aramada en fazla 9 kişi seçebilirsiniz.',
    rooms: 'Kaç oda gerekiyor? Bir odada en fazla beş yetişkin kalabilir.',
    route: 'Sadece Mekke’yi mi, yoksa iki şehri de mi ziyaret edeceksiniz? İkisini de seçerseniz ilk durağınızı belirtin.',
    split: 'Medine’de kaç gece kalmak istersiniz? Mekke için en az bir gece ayırın.',
    access: 'Otel bilgileri yürüme mesafesini veya odanın erişilebilirliğini doğrulamaya yetmiyor. Ekibimize danışmak ister misiniz?',
    stale: 'Bilgilerin geçerlilik süresi doldu. Seçenekleri ve fiyatları tekrar kontrol edeyim mi?',
    unavailable: 'Kepler’den bilgi alınamadı. Aynı koşullarla tekrar arayayım mı?',
    partial: 'Bilgilerin yalnızca bir kısmı geldi. Şu anda toplam tutar hesaplanamıyor ve rezervasyon yapılamıyor.',
    empty: 'Bu tarihlerde uygun seçenek bulamadım. Yakın tarihlere bakayım mı?',
    direct: 'İstediğiniz koşullarda direkt uçuş bulamadım. Aktarmalı uçuşlara da bakayım mı?',
    capacity: 'Tüm gruba uygun bir seçenek bulamadım. Oda sayısını değiştirelim mi?',
    hotel: 'Bu koşullara uygun otel bulamadım. Aramayı genişleteyim mi?',
    ready: 'Seçenekleri toplam tutara göre düşükten yükseğe sıraladım. Kepler tahminlerine hizmet bedelleri dahildir. Müsaitlik henüz doğrulanmadı.',
    overBudget: 'Bulduğum en düşük tutar grubun toplam bütçesini {gap} aşıyor. Başka tarihlere bakayım mı?',
    train: 'Haremeyn treninin tahmini ekonomi sınıfı ücreti dahildir. Bilet düzenlenmedi.'
  },
  id: {
    origin: 'Anda ingin terbang dari kota mana di Uzbekistan?',
    dates: 'Kapan Anda ingin berangkat dan pulang? Anda bisa berangkat paling cepat besok dan menginap 1–30 malam.',
    party: 'Berapa jumlah orang dewasa, anak-anak, dan bayi yang ikut? Maksimal 9 orang per pencarian.',
    rooms: 'Berapa kamar yang Anda butuhkan? Satu kamar dapat menampung hingga lima orang dewasa.',
    route: 'Anda ingin mengunjungi Makkah saja atau kedua kota? Jika keduanya, sebutkan kota yang ingin Anda kunjungi lebih dulu.',
    split: 'Berapa malam Anda ingin menginap di Madinah? Sisakan minimal satu malam untuk Makkah.',
    access: 'Informasi hotel belum cukup untuk memastikan jarak berjalan kaki atau aksesibilitas kamar. Ingin menanyakannya kepada tim kami?',
    stale: 'Data ini sudah kedaluwarsa. Periksa lagi pilihan dan harganya?',
    unavailable: 'Data dari Kepler belum bisa diambil. Ulangi pencarian dengan kriteria yang sama?',
    partial: 'Baru sebagian data yang tersedia. Total biaya belum dapat dihitung dan pemesanan belum tersedia.',
    empty: 'Tidak ada pilihan yang sesuai untuk tanggal tersebut. Coba tanggal terdekat?',
    direct: 'Tidak ada penerbangan langsung yang sesuai. Pertimbangkan penerbangan dengan transit?',
    capacity: 'Belum ada pilihan yang dapat menampung seluruh rombongan. Ubah jumlah kamar?',
    hotel: 'Tidak ada hotel yang memenuhi kriteria tersebut. Perluas pencarian?',
    ready: 'Pilihan diurutkan dari total biaya terendah. Perkiraan Kepler sudah termasuk biaya layanan. Ketersediaan belum dikonfirmasi.',
    overBudget: 'Total terendah yang saya temukan melampaui anggaran seluruh rombongan sebesar {gap}. Coba tanggal lain?',
    train: 'Perkiraan ini mencakup tarif kereta Haramain kelas ekonomi. Tiket belum diterbitkan.'
  },
  ms: {
    origin: 'Anda ingin berlepas dari bandar mana di Uzbekistan?',
    dates: 'Bilakah tarikh pergi dan balik anda? Anda boleh berlepas seawal esok dan menginap selama 1–30 malam.',
    party: 'Berapa orang dewasa, kanak-kanak dan bayi yang akan ikut serta? Maksimum 9 orang bagi setiap carian.',
    rooms: 'Berapa bilik yang anda perlukan? Setiap bilik boleh memuatkan sehingga lima orang dewasa.',
    route: 'Anda mahu melawat Makkah sahaja atau kedua-dua bandar? Jika kedua-duanya, nyatakan bandar pertama pilihan anda.',
    split: 'Berapa malam anda ingin menginap di Madinah? Peruntukkan sekurang-kurangnya satu malam untuk Makkah.',
    access: 'Maklumat hotel tidak mencukupi untuk mengesahkan jarak berjalan kaki atau kemudahan akses bilik. Ingin bertanya kepada pasukan kami?',
    stale: 'Maklumat ini sudah luput. Mahu saya semak semula pilihan dan harga?',
    unavailable: 'Data daripada Kepler tidak dapat diperoleh. Mahu saya ulang carian dengan syarat yang sama?',
    partial: 'Hanya sebahagian data diterima. Jumlah kos belum dapat dikira dan tempahan belum boleh dibuat.',
    empty: 'Tiada pilihan yang sepadan dengan tarikh ini. Mahu semak tarikh yang berdekatan?',
    direct: 'Tiada penerbangan terus yang sepadan. Mahu pertimbangkan penerbangan transit?',
    capacity: 'Tiada pilihan yang sesuai untuk seluruh rombongan. Mahu ubah bilangan bilik?',
    hotel: 'Tiada hotel yang sepadan dengan pilihan anda. Mahu luaskan carian?',
    ready: 'Pilihan disusun mengikut jumlah kos terendah dahulu. Anggaran Kepler termasuk fi perkhidmatan. Ketersediaan belum disahkan.',
    overBudget: 'Jumlah terendah yang saya temui melebihi bajet seluruh rombongan sebanyak {gap}. Mahu semak tarikh lain?',
    train: 'Anggaran ini termasuk tambang kereta api Haramain kelas ekonomi. Tiket belum dikeluarkan.'
  }
}

export function explain(locale, reason, q = {}, offers = []) {
  const text = Object.hasOwn(copy, locale) ? copy[locale] : copy.en
  if (!Object.hasOwn(text, reason) || reason === 'train') return text.unavailable
  if (reason === 'overBudget') {
    const people = q.budgetScope === 'person' ? q.adults + (q.children ?? 0) + (q.infants ?? 0) : 1
    const total = offers?.[0]?.totalCents
    if (!Number.isSafeInteger(total) || !Number.isSafeInteger(q.budgetUsd) || q.budgetUsd <= 0 ||
        !Number.isSafeInteger(people) || people < 1 || people > 9) return text.partial
    const cents = total - q.budgetUsd * 100 * people
    if (!Number.isSafeInteger(cents) || cents <= 0) return text.partial
    const units = (cents / 100).toFixed(cents % 100 === 0 ? 0 : 2)
    const gap = locale === 'ar' ? '\u2066' + units + ' USD\u2069' : units + ' USD'
    return text.overBudget.replace('{gap}', gap)
  }
  return reason === 'ready' && q.train ? text.ready + ' ' + text.train : text[reason]
}
