//! Shows the program in Arabic. Everything is made and saved in English, and
//! only translated when it is shown, so files and exports stay the same in
//! every language and old reports are translated too.

use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Globalization::GetUserDefaultUILanguage;

static ARABIC: AtomicBool = AtomicBool::new(false);

/// Keeps what is between them from left to right, inside a sentence that runs
/// from right to left.
const OPEN: char = '\u{202A}';
const CLOSE: char = '\u{202C}';

/// 0 follows Windows, 1 is English, 2 is Arabic.
pub fn choose(language: u32) {
    const PRIMARY: u16 = 0x3FF;
    const ARABIC_ID: u16 = 1;
    let arabic = match language {
        0 => (unsafe { GetUserDefaultUILanguage() } & PRIMARY) == ARABIC_ID,
        language => language == 2,
    };
    ARABIC.store(arabic, Ordering::Relaxed);
}

pub fn arabic() -> bool {
    ARABIC.load(Ordering::Relaxed)
}

/// Whether a text has to run from right to left.
pub fn has_arabic(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '\u{0600}'..='\u{06FF}'))
}

/// The text in the chosen language. What is unknown stays as it is.
pub fn tr(text: &str) -> String {
    let translated = if arabic() { translate(text) } else { None };
    translated.unwrap_or_else(|| text.into())
}

fn translate(text: &str) -> Option<String> {
    if !text.contains(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    if let Some(done) = one(text) {
        return Some(done);
    }
    if text.contains(". ") {
        // Sentence by sentence. A name may contain a dot, so not all may be known.
        let mut known = false;
        let count = text.matches(". ").count();
        let parts: Vec<String> = text
            .split(". ")
            .enumerate()
            .map(|(i, part)| {
                let part = if i < count { format!("{part}.") } else { part.into() };
                let done = translate(&part);
                known |= done.is_some();
                done.unwrap_or(part)
            })
            .collect();
        return known.then(|| parts.join(" "));
    }
    if text.contains(", ") {
        // A list, but only when all of it is known.
        let parts: Option<Vec<String>> = text.split(", ").map(translate).collect();
        return parts.map(|p| p.join("، "));
    }
    None
}

/// Looks up one text, with or without the dot at its end.
fn one(text: &str) -> Option<String> {
    let exact = |text: &str| FIXED.iter().find(|f| f.0 == text).map(|f| fill(f.1, &[]));
    if let Some(done) = exact(text) {
        return Some(done);
    }
    let (body, dot) = text.strip_suffix('.').map_or((text, ""), |body| (body, "."));
    if let Some(done) = exact(body) {
        return Some(done + dot);
    }
    PATTERNS.iter().find_map(|(english, arabic)| {
        // Only those with several sentences may match several.
        if body.contains(". ") && !english.contains(". ") {
            return None;
        }
        Some(fill(arabic, &matches(english, body)?) + dot)
    })
}

/// What stands in a text at each `{}` (anything) or `{n}` (a number).
fn matches<'a>(pattern: &str, text: &'a str) -> Option<Vec<&'a str>> {
    let number = |t: &str| {
        t.starts_with(|c: char| c.is_ascii_digit())
            && t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ':'))
    };
    let mut found = Vec::new();
    let open = pattern.find('{')?;
    let mut rest = text.strip_prefix(&pattern[..open])?;
    let mut pattern = &pattern[open..];
    loop {
        let close = pattern.find('}')? + 1;
        let (hole, after) = pattern.split_at(close);
        let end = after.find('{').unwrap_or(after.len());
        let (literal, next) = after.split_at(end);
        let at = match (next.is_empty(), literal.is_empty()) {
            (true, _) => rest.len() - rest.strip_suffix(literal).map(|_| literal.len())?,
            (false, true) => 0,
            (false, false) => rest.find(literal)?,
        };
        let value = &rest[..at];
        if hole == "{n}" && !number(value) {
            return None;
        }
        found.push(value);
        rest = &rest[at + literal.len()..];
        if next.is_empty() {
            return Some(found);
        }
        pattern = next;
    }
}

/// Puts the values into the Arabic text. `{0}` is the first value. `[` and `]`
/// keep a part from left to right. `{0:ثانية:ثانيتين:ثوان:ثانية}` counts: the
/// words for one, two, a few (3 to 10) and more.
fn fill(arabic: &str, values: &[&str]) -> String {
    let mut out = String::new();
    let mut rest = arabic;
    while let Some(at) = rest.find(['{', '[', ']']) {
        out += &rest[..at];
        let mark = rest.as_bytes()[at];
        rest = &rest[at + 1..];
        if mark != b'{' {
            out.push(if mark == b'[' { OPEN } else { CLOSE });
            continue;
        }
        let Some((hole, after)) = rest.split_once('}') else { break };
        rest = after;
        let mut parts = hole.split(':');
        let index: usize = parts.next().and_then(|i| i.parse().ok()).unwrap_or(0);
        let value = values.get(index).copied().unwrap_or("");
        let words: Vec<&str> = parts.collect();
        if let [single, double, few, many] = words[..] {
            out += &match value.parse::<u64>() {
                Ok(1) => single.to_string(),
                Ok(2) => double.to_string(),
                Ok(n) if (3..=10).contains(&(n % 100)) => format!("{value} {few}"),
                _ => format!("{value} {many}"),
            };
            continue;
        }
        let value = translate(value).unwrap_or_else(|| value.into());
        let foreign = !has_arabic(&value) && value.contains(|c: char| c.is_alphabetic());
        if foreign {
            out.push(OPEN);
        }
        out += &value;
        if foreign {
            out.push(CLOSE);
        }
    }
    out + rest
}

/// Texts that are always the same. Without the dot at their end.
const FIXED: &[(&str, &str)] = &[
    // Pages and parts
    ("Live", "الآن"),
    ("History", "السجل"),
    ("Checkup", "الفحص"),
    ("Settings", "الإعدادات"),
    ("CPU", "المعالج"),
    ("Memory", "الذاكرة"),
    ("memory", "الذاكرة"),
    ("Graphics", "كرت الشاشة"),
    ("graphics card", "كرت الشاشة"),
    ("GPU heat", "حرارة الكرت"),
    ("Disk", "القرص"),
    ("Ping", "البنق"),
    ("ping", "البنق"),
    // Live
    ("Starting", "يبدأ الآن"),
    ("All smooth", "كل شيء سلس"),
    ("Something is frozen", "يوجد شيء متجمد"),
    ("Something just froze", "تجمد شيء قبل قليل"),
    ("Memory is almost full", "الذاكرة شبه ممتلئة"),
    ("The CPU is very busy", "المعالج مشغول جدًا"),
    ("The disk is very busy", "القرص مشغول جدًا"),
    ("Close programs you do not need to free some", "أغلق البرامج التي لا تحتاجها لتوفير مساحة"),
    (
        "The graphics card is fully used, which is normal in games",
        "كرت الشاشة يعمل بكامل طاقته، وهذا طبيعي في الألعاب",
    ),
    ("Nothing much", "لا شيء يذكر"),
    ("Highest", "الأعلى"),
    ("waiting", "ينتظر"),
    ("no answer", "لا يوجد رد"),
    ("dropped", "انقطع"),
    ("You can close this window. It keeps watching", "يمكنك إغلاق النافذة، وسيستمر في المراقبة"),
    (
        "Point at a chart to go back in time. Click it for a report about that moment",
        "مرر المؤشر على رسم لترجع بالوقت، واضغط عليه لترى تقريرًا عن تلك اللحظة",
    ),
    ("Show graphics", "أظهر كرت الشاشة"),
    ("Show gaming parts", "أظهر أقسام الألعاب"),
    ("Programs now", "البرامج الآن"),
    ("Recent freezes", "آخر التجمدات"),
    ("Freezes in the last 7 days", "التجمدات في آخر 7 أيام"),
    ("Nothing yet", "لا يوجد شيء بعد"),
    ("Sun", "الأحد"),
    ("Mon", "الاثنين"),
    ("Tue", "الثلاثاء"),
    ("Wed", "الأربعاء"),
    ("Thu", "الخميس"),
    ("Fri", "الجمعة"),
    ("Sat", "السبت"),
    // Welcome and install
    ("Welcome to WhyLag?", "أهلًا بك في [WhyLag?]"),
    (
        "Finds out why your PC, a game or an app froze",
        "يعرف لك سبب تجمد جهازك أو لعبة أو برنامج",
    ),
    ("It watches quietly", "يراقب بهدوء"),
    (
        "You can close the window. It stays next to the clock",
        "يمكنك إغلاق النافذة، ويبقى بجانب الساعة",
    ),
    ("You see what most likely caused it", "سترى السبب الأرجح"),
    ("Try what it suggests", "جرب ما يقترحه"),
    ("It changes nothing unless you allow it", "لا يغير شيئًا إلا إذا سمحت له"),
    ("Start", "ابدأ"),
    ("See an example", "شاهد مثالًا"),
    ("Update WhyLag?", "تحديث [WhyLag?]"),
    ("Install WhyLag?", "تثبيت [WhyLag?]"),
    ("Update", "تحديث"),
    ("Check for updates", "ابحث عن تحديث"),
    ("Try again", "حاول مجددًا"),
    ("Looks on GitHub, only when you click", "يبحث في [GitHub] عند الضغط فقط"),
    ("Looking for a newer version...", "يبحث عن إصدار أحدث..."),
    ("You have the latest version", "لديك آخر إصدار"),
    ("Downloading the new version...", "ينزّل الإصدار الجديد..."),
    ("WhyLag? closes and opens again", "سيُغلق [WhyLag?] ثم يفتح من جديد"),
    ("GitHub did not answer", "لم يرد [GitHub]"),
    ("Check your internet and try again", "تأكد من الإنترنت ثم حاول مجددًا"),
    ("The newest version cannot be downloaded right now", "لا يمكن تنزيل آخر إصدار الآن"),
    ("Try again later", "حاول لاحقًا"),
    ("The download was damaged, so nothing was changed", "التنزيل تالف، لذلك لم يتغير شيء"),
    ("The download could not be saved, so nothing was changed", "تعذر حفظ التنزيل، لذلك لم يتغير شيء"),
    (
        "Windows did not open the new version, so nothing was changed",
        "لم يفتح ويندوز الإصدار الجديد، لذلك لم يتغير شيء",
    ),
    ("WhyLag? could not be updated", "تعذر تحديث [WhyLag?]"),
    ("Install", "تثبيت"),
    ("Not now", "ليس الآن"),
    ("Opens like any other program", "يفتح مثل أي برنامج آخر"),
    (
        "Press the Windows key and type WhyLag",
        "اضغط زر ويندوز واكتب [WhyLag]",
    ),
    ("One fixed place", "مكان واحد ثابت"),
    (
        "You can delete the file you opened afterwards",
        "يمكنك حذف الملف الذي فتحته بعد ذلك",
    ),
    ("Easy to remove", "إزالته سهلة"),
    (
        "In Windows Settings, under Installed apps",
        "من إعدادات ويندوز، قسم التطبيقات المثبتة",
    ),
    // Checkup
    ("Why slow?", "لماذا هو بطيء؟"),
    ("Health", "حالة الجهاز"),
    ("Startup", "بدء التشغيل"),
    ("Still watching", "ما زال يراقب"),
    ("Nothing slows it down", "لا شيء يبطئه"),
    ("Here is why", "هذا هو السبب"),
    (
        "It needs a minute of readings first. Check again soon",
        "يحتاج دقيقة من القراءات أولًا، أعد الفحص بعد قليل",
    ),
    (
        "Nothing took too much lately. If it gets slow, check again",
        "لم يستهلك شيء أكثر من اللازم مؤخرًا. إذا صار بطيئًا أعد الفحص",
    ),
    ("What took too much in the last minutes", "ما استهلك أكثر من اللازم في الدقائق الأخيرة"),
    ("Check again", "أعد الفحص"),
    ("Looking...", "جارٍ الفحص..."),
    ("All good", "كل شيء جيد"),
    ("1 thing to look at", "شيء واحد للمراجعة"),
    ("Drives, restarts and startup programs", "الأقراص وإعادة التشغيل وبرامج البدء"),
    ("This page only looks. It changes nothing", "هذه الصفحة تفحص فقط، ولا تغير أي شيء"),
    ("Open", "افتح"),
    ("Windows gets slow without room", "ويندوز يبطئ إذا لم تتوفر مساحة"),
    ("Enough room on the drives", "المساحة كافية في الأقراص"),
    (
        "Choose Restart, not Shut down. That clears up a lot",
        "اختر إعادة التشغيل وليس إيقاف التشغيل، فهذا يحل الكثير",
    ),
    ("Restarted recently", "أعيد تشغيله مؤخرًا"),
    ("Now and then a restart is good", "إعادة التشغيل من وقت لآخر مفيدة"),
    ("An update waits for a restart", "يوجد تحديث ينتظر إعادة التشغيل"),
    ("Windows can be slow until then", "قد يكون ويندوز بطيئًا حتى ذلك الوقت"),
    ("Battery saver is on", "وضع توفير البطارية مفعل"),
    ("It makes the PC slower on purpose", "وهو يبطئ الجهاز عمدًا"),
    ("Turning some off makes the start faster", "إيقاف بعضها يسرع بدء التشغيل"),
    ("See which ones under Startup", "تجدها في قسم بدء التشغيل"),
    ("No program starts with Windows", "لا يوجد برنامج يبدأ مع ويندوز"),
    ("1 program starts with Windows", "برنامج واحد يبدأ مع ويندوز"),
    ("That keeps the start fast", "وهذا يبقي بدء التشغيل سريعًا"),
    ("An SSD would help most", "أكثر ما سيفيدك قرص [SSD]"),
    (
        "Windows is on an old kind of disk. A new SSD makes the biggest difference",
        "ويندوز مثبت على قرص من النوع القديم، وقرص [SSD] جديد يصنع أكبر فرق",
    ),
    ("Is an upgrade worth it?", "هل تستحق الترقية؟"),
    ("More memory would help", "زيادة الذاكرة ستفيدك"),
    ("The processor is often at its limit", "المعالج يصل حده كثيرًا"),
    ("No upgrade needed", "لا تحتاج ترقية"),
    ("None of your programs starts with Windows", "لا يبدأ أي من برامجك مع ويندوز"),
    ("And 1 more for all users, often a driver", "وأيضًا برنامج لكل المستخدمين، غالبًا تعريف"),
    ("Windows Security", "أمان ويندوز"),
    ("Open Windows Settings", "افتح إعدادات ويندوز"),
    (
        "Those without a switch, and apps from the Microsoft Store, can only be turned off there. \
         Leave antivirus and drivers on",
        "ما ليس له مفتاح هنا، وتطبيقات متجر مايكروسوفت، تتوقف من هناك فقط. اترك مكافح \
         الفيروسات والتعريفات مفعلة",
    ),
    // Help while it is slow
    ("Is the PC slow?", "الجهاز بطيء؟"),
    ("See why, and what you can do", "اعرف السبب وما يمكنك فعله"),
    ("Help me", "ساعدني"),
    ("You can close", "يمكنك إغلاق"),
    ("Close", "أغلقه"),
    ("It may be asking you to save", "ربما يسألك عن الحفظ"),
    ("This takes a few seconds", "يستغرق هذا بضع ثوان"),
    (
        "Its window is closed, but it runs on, usually next to the clock",
        "أغلقت نافذته، لكنه ما زال يعمل، غالبًا بجانب الساعة",
    ),
    ("Right-click its icon there to exit it", "اضغط على أيقونته هناك بالزر الأيمن واختر الخروج"),
    ("Look at its window", "انظر إلى نافذته"),
    (
        "It has no window any more, or it runs as administrator",
        "إما أن نافذته لم تعد موجودة، أو أنه يعمل بصلاحيات المسؤول",
    ),
    ("Close it yourself", "أغلقه بنفسك"),
    ("Save your work in it first", "احفظ عملك فيه أولًا"),
    ("WhyLag? may not close programs yet", "لم تسمح بعد لبرنامج [WhyLag?] بإغلاق البرامج"),
    (
        "It only asks them to close, like a click on X",
        "هو يطلب منها الإغلاق فقط، كأنك ضغطت على علامة الإغلاق",
    ),
    (
        "WhyLag? may not change startup programs yet",
        "لم تسمح بعد لبرنامج [WhyLag?] بتغيير برامج بدء التشغيل",
    ),
    (
        "It only uses the same switch as Windows Settings",
        "هو يستخدم فقط المفتاح نفسه الموجود في إعدادات ويندوز",
    ),
    (
        "Do you allow it? You can turn it off again in Settings, under Permissions",
        "هل تسمح بذلك؟ يمكنك إيقافه لاحقًا من الإعدادات، قسم الصلاحيات",
    ),
    ("Windows did not allow the change", "لم يسمح ويندوز بهذا التغيير"),
    ("Why is the PC slow?", "لماذا الجهاز بطيء؟"),
    ("The PC is busy and may be slow", "الجهاز مشغول وقد يكون بطيئًا"),
    ("Click to see why and what you can do", "اضغط لتعرف السبب وما يمكنك فعله"),
    ("Click to see what you can do", "اضغط لترى ما يمكنك فعله"),
    ("Tell me when the PC is slow", "نبهني إذا كان الجهاز بطيئًا"),
    ("Busy for a minute, and no game is open", "إذا بقي مشغولًا دقيقة ولم تكن في لعبة"),
    ("Permissions", "الصلاحيات"),
    ("Close programs", "إغلاق البرامج"),
    ("Only when you click Close, and it asks first", "فقط عندما تضغط «أغلقه»، ويسألك قبلها"),
    ("Change startup programs", "تغيير برامج بدء التشغيل"),
    (
        "Only those you switch. You can turn them on again",
        "فقط ما تغيره أنت، ويمكنك إعادته متى شئت",
    ),
    (
        "Off until you allow it. WhyLag? works without them too, and never needs administrator rights",
        "متوقفة حتى تسمح بها. [WhyLag?] يعمل بدونها أيضًا، ولا يحتاج صلاحيات المسؤول أبدًا",
    ),
    ("Last 30 days", "آخر 30 يومًا"),
    ("Memory almost full", "الذاكرة شبه ممتلئة"),
    ("Processor fully busy", "المعالج مشغول بالكامل"),
    ("none", "لا يوجد"),
    ("Today", "اليوم"),
    ("It fills up day by day while WhyLag? runs", "يمتلئ يومًا بعد يوم ما دام [WhyLag?] يعمل"),
    // Why it is slow
    ("Too much is open at once", "أشياء كثيرة مفتوحة معًا"),
    ("Close some of its tabs", "أغلق بعض تبويباته"),
    ("Close programs you do not need", "أغلق البرامج التي لا تحتاجها"),
    ("Close it if you do not need it", "أغلقه إذا كنت لا تحتاجه"),
    ("Memory was almost full", "كانت الذاكرة شبه ممتلئة"),
    ("The processor is overloaded", "المعالج عليه حمل زائد"),
    (
        "Many programs work at the same time. Close some that you do not need",
        "برامج كثيرة تعمل في الوقت نفسه، أغلق بعض ما لا تحتاجه",
    ),
    ("The disk is overloaded", "القرص عليه حمل زائد"),
    (
        "Files open slowly because the disk cannot keep up. Wait for copies, downloads and \
         updates to finish",
        "الملفات تفتح ببطء لأن القرص لا يلحق. انتظر حتى ينتهي النسخ والتنزيل والتحديثات",
    ),
    ("One program works a lot", "برنامج واحد يعمل كثيرًا"),
    ("That is fine while it does something for you", "لا بأس بذلك ما دام ينجز لك شيئًا"),
    ("It is part of Windows, so let it finish", "هو جزء من ويندوز، فدعه ينتهي"),
    ("Let it finish, or close it", "دعه ينتهي، أو أغلقه"),
    // Reports
    ("This is only an example. Nothing froze", "هذا مثال فقط، لم يتجمد شيء"),
    ("Copied", "تم النسخ"),
    ("Copy report", "انسخ التقرير"),
    ("What you can do", "ما الذي يمكنك فعله"),
    ("Likely culprit", "السبب الأرجح"),
    ("Low confidence", "ثقة منخفضة"),
    ("Medium confidence", "ثقة متوسطة"),
    ("High confidence", "ثقة عالية"),
    ("Froze, then closed", "تجمد ثم أغلق"),
    ("Froze", "تجمد"),
    ("Stuttered", "تقطيع"),
    ("Crashed", "انهار"),
    ("No freeze noticed", "لم يلاحظ أي تجمد"),
    ("What stood out", "أبرز ما ظهر"),
    ("No single program is behind it", "لا يقف وراءه برنامج واحد"),
    ("The PC", "الجهاز"),
    ("The whole PC", "الجهاز كله"),
    ("No clear cause", "لا يوجد سبب واضح"),
    ("Nothing stood out in the readings", "لم يبرز شيء في القراءات"),
    ("No readings were kept", "لم تحفظ قراءاته"),
    ("noticed by itself", "لوحظ تلقائيًا"),
    ("Memory was full", "الذاكرة كانت ممتلئة"),
    ("The CPU was too busy", "المعالج كان مشغولًا جدًا"),
    ("Graphics memory was full", "ذاكرة كرت الشاشة كانت ممتلئة"),
    ("The processor slowed down", "المعالج خفض سرعته"),
    ("Slow processor", "بطء المعالج"),
    ("Heat or saving power can cause this", "قد يكون السبب الحرارة أو توفير الطاقة"),
    ("Clean the dust out of the fans", "نظف المراوح من الغبار"),
    ("On a laptop, plug in the charger", "وإذا كان لابتوب، وصله بالشاحن"),
    ("The graphics card was fully used", "كرت الشاشة كان يعمل بكامل طاقته"),
    ("The disk was too slow", "القرص كان بطيئًا جدًا"),
    ("The PC shut down suddenly", "انطفأ الجهاز فجأة"),
    ("Graphics memory", "ذاكرة كرت الشاشة"),
    ("Graphics card", "كرت الشاشة"),
    ("Connection", "الاتصال"),
    ("Heat", "الحرارة"),
    ("Stutter", "تقطيع"),
    ("no clear cause", "بلا سبب واضح"),
    ("Graphics driver", "تعريف كرت الشاشة"),
    ("Hardware", "عتاد الجهاز"),
    ("Crash", "انهيار"),
    ("Sudden shutdown", "انطفاء مفاجئ"),
    ("Disk errors", "أخطاء في القرص"),
    ("Hardware error", "خطأ في العتاد"),
    ("Graphics card heat", "حرارة كرت الشاشة"),
    ("Internet connection", "الاتصال بالإنترنت"),
    ("Router or Wi-Fi", "الراوتر أو الواي فاي"),
    ("Was this right?", "هل كان هذا صحيحًا؟"),
    ("Yes", "نعم"),
    ("No", "لا"),
    ("Thank you", "شكرًا لك"),
    ("Noted, thank you", "تم تسجيله، شكرًا لك"),
    ("It is in History", "تجده في السجل"),
    ("But something did freeze", "لكن شيئًا ما تجمد فعلًا"),
    ("Shaded: frozen or stuttering", "المظلل: تجمد أو تقطيع"),
    ("Shaded: frozen", "المظلل: تجمد"),
    ("Shaded: stuttering", "المظلل: تقطيع"),
    ("Click a freeze to see its report here", "اضغط على تجمد لترى تقريره هنا"),
    ("Highest in the last minute", "الأعلى في الدقيقة الأخيرة"),
    ("It just started and has not seen enough yet", "بدأ للتو ولم يراقب وقتًا كافيًا بعد"),
    ("No single program stood out", "لم يبرز برنامج واحد"),
    ("Close programs you are not using", "أغلق البرامج التي لا تستخدمها"),
    (
        "If it happened earlier, maximize the window and click that moment in a chart",
        "إذا حدث قبل ذلك، كبر النافذة واضغط على تلك اللحظة في الرسم",
    ),
    ("Very short stutters are not always noticed", "التقطيع القصير جدًا لا يلاحظ دائمًا"),
    (
        "It crashed inside the graphics driver, so install the newest one",
        "انهار داخل تعريف كرت الشاشة، فثبت أحدث تعريف",
    ),
    ("It is working again", "عاد للعمل"),
    (
        "If this keeps happening, restart it or look for an update",
        "إذا تكرر ذلك، أعد تشغيله أو ابحث عن تحديث له",
    ),
    ("Give it a minute", "أعطه دقيقة"),
    ("If it does not come back, restart the PC", "إذا لم يعد، أعد تشغيل الجهاز"),
    (
        "If it stays frozen, close it in Task Manager",
        "إذا بقي متجمدًا، أغلقه من مدير المهام",
    ),
    ("A little of this while a game loads is normal", "القليل من هذا أثناء تحميل اللعبة طبيعي"),
    (
        "If you were still using it, open it again and see if it comes back",
        "إذا كنت ما زلت تستخدمه، افتحه مرة أخرى وانظر هل يتكرر",
    ),
    ("If it keeps crashing, update it or repair its files", "إذا استمر في الانهيار، حدثه أو أصلح ملفاته"),
    ("Windows Defender is probably scanning", "الأرجح أن [Windows Defender] يفحص الجهاز"),
    ("Windows is installing updates", "ويندوز يثبت تحديثات"),
    ("Let it finish", "دعه ينتهي"),
    (
        "This is part of Windows, so do not close it",
        "هذا جزء من ويندوز، فلا تغلقه",
    ),
    ("If it keeps happening, restart the PC", "إذا تكرر ذلك، أعد تشغيل الجهاز"),
    ("Install the newest graphics driver", "ثبت أحدث تعريف لكرت الشاشة"),
    ("If you overclocked the card, undo that", "إذا كنت قد كسرت سرعة الكرت، فأرجعها"),
    (
        "Windows noted that the graphics driver stopped answering and was restarted",
        "سجل ويندوز أن تعريف كرت الشاشة توقف عن الاستجابة وأعيد تشغيله",
    ),
    ("Back up your files", "احفظ نسخة احتياطية من ملفاتك"),
    (
        "Then check the cable, or try without USB drives",
        "ثم افحص الكيبل، أو جرب بدون أقراص [USB]",
    ),
    (
        "Windows noted errors while reading or writing a disk",
        "سجل ويندوز أخطاء أثناء القراءة أو الكتابة على قرص",
    ),
    (
        "If you overclocked the processor or memory, undo that",
        "إذا كنت قد كسرت سرعة المعالج أو الذاكرة، فأرجعها",
    ),
    ("If it keeps happening, have the PC checked", "إذا تكرر ذلك، افحص الجهاز عند مختص"),
    (
        "Windows noted an error in the processor, the memory or a part next to them",
        "سجل ويندوز خطأ في المعالج أو الذاكرة أو قطعة مرتبطة بهما",
    ),
    (
        "Programs had to wait while Windows moved memory from disk",
        "اضطرت البرامج للانتظار بينما ينقل ويندوز الذاكرة من القرص",
    ),
    (
        "In the game, lower the texture quality, and close other programs that draw a lot",
        "خفض جودة الخامات في اللعبة، وأغلق البرامج الأخرى التي تستهلك كرت الشاشة",
    ),
    (
        "Close programs that draw a lot, such as videos or games",
        "أغلق البرامج التي تستهلك كرت الشاشة، مثل الفيديو أو الألعاب",
    ),
    (
        "That is normal for many games, but it can feel like lag",
        "هذا طبيعي في ألعاب كثيرة، لكنك قد تشعر به كتقطيع",
    ),
    (
        "Clean the dust out of the PC and give its fans room",
        "نظف الجهاز من الغبار واترك مساحة للمراوح",
    ),
    ("A frame rate limit helps too", "تحديد عدد الفريمات يساعد أيضًا"),
    (
        "Pause downloads and uploads, or use a cable instead of Wi-Fi",
        "أوقف التنزيل والرفع مؤقتًا، أو استخدم كيبل بدل الواي فاي",
    ),
    (
        "Move closer to the router, use a cable, or restart the router",
        "اقترب من الراوتر، أو استخدم كيبل، أو أعد تشغيل الراوتر",
    ),
    (
        "The problem is probably at your internet provider",
        "المشكلة على الأرجح من شركة الإنترنت",
    ),
    (
        "Check the router, then your internet provider",
        "افحص الراوتر، ثم راجع شركة الإنترنت",
    ),
    ("It is not clear which program caused it", "لا يتضح أي برنامج سببه"),
    ("A disk that stops answering may be failing", "القرص الذي يتوقف عن الاستجابة قد يكون على وشك التلف"),
    (
        "Wait for copies, downloads and updates to finish",
        "انتظر حتى ينتهي النسخ والتنزيل والتحديثات",
    ),
    ("The PC went off without shutting Windows down", "انطفأ الجهاز دون إيقاف تشغيل ويندوز"),
    (
        "That happens when the power fails, when the power button is held, or when the PC froze \
         completely",
        "يحدث ذلك عند انقطاع الكهرباء، أو الضغط المطول على زر التشغيل، أو تجمد الجهاز بالكامل",
    ),
    ("Nothing, if you turned it off yourself", "لا شيء، إذا أطفأته بنفسك"),
    (
        "If it keeps happening, check the power cable and whether the PC gets too hot",
        "إذا تكرر ذلك، افحص كيبل الكهرباء وهل يسخن الجهاز كثيرًا",
    ),
    ("Once is nothing to worry about", "مرة واحدة لا تدعو للقلق"),
    (
        "If it keeps happening, install Windows updates and the newest graphics driver, and \
         search the web for the code",
        "إذا تكرر ذلك، ثبت تحديثات ويندوز وأحدث تعريف لكرت الشاشة، وابحث عن الرمز في الإنترنت",
    ),
    // History
    ("Freezes", "التجمدات"),
    ("Programs", "البرامج"),
    ("Games", "الألعاب"),
    (
        "Nothing yet. When something freezes, it shows up here",
        "لا يوجد شيء بعد. عندما يتجمد شيء سيظهر هنا",
    ),
    (
        "No program came up more than once in the last 7 days",
        "لم يتكرر أي برنامج في آخر 7 أيام",
    ),
    ("Show all", "أظهر الكل"),
    ("Newer", "الأحدث"),
    ("Older", "الأقدم"),
    ("Click a freeze to see its report", "اضغط على تجمد لترى تقريره"),
    (
        "Nothing yet. Programs that froze or caused a freeze show up here",
        "لا يوجد شيء بعد. البرامج التي تجمدت أو سببت تجمدًا ستظهر هنا",
    ),
    ("Programs that froze or caused a freeze", "برامج تجمدت أو سببت تجمدًا"),
    ("Click a program to see its freezes", "اضغط على برنامج لترى تجمداته"),
    ("once", "مرة واحدة"),
    (
        "Nothing yet. Play a game for a few minutes, and once you close it, its summary shows up here",
        "لا يوجد شيء بعد. العب لعبة لبضع دقائق، وعندما تغلقها سيظهر ملخصها هنا",
    ),
    (
        "Turned off. Turn on \"Remember games\" in Settings",
        "هذه الميزة متوقفة. فعل «تذكر الألعاب» من الإعدادات",
    ),
    ("How each game went, once you closed it", "كيف كانت كل لعبة بعد إغلاقها"),
    ("Worse than usual", "أسوأ من المعتاد"),
    ("Better than usual", "أفضل من المعتاد"),
    ("Hotter than usual", "أسخن من المعتاد"),
    ("As usual", "كالمعتاد"),
    ("no freezes", "بلا تجمد"),
    ("1 freeze", "تجمد واحد"),
    ("no stutter", "بلا تقطيع"),
    ("stuttered once", "تقطيع مرة واحدة"),
    // Settings
    ("General", "عام"),
    ("Watching", "المراقبة"),
    ("Notices", "التنبيهات"),
    ("Data", "البيانات"),
    ("Language", "اللغة"),
    ("Auto follows Windows", "التلقائي يتبع ويندوز"),
    ("Auto", "تلقائي"),
    ("Used for", "الاستخدام"),
    ("Changes what you see", "يغير ما يظهر لك"),
    ("Gaming", "ألعاب"),
    ("Balanced", "متوازن"),
    ("Work", "عمل"),
    ("Show gaming parts too", "أظهر أقسام الألعاب أيضًا"),
    ("Graphics card, games and stutters", "كرت الشاشة والألعاب والتقطيع"),
    ("Start with Windows", "البدء مع ويندوز"),
    ("Starts quietly, without this window", "يبدأ بهدوء، دون هذه النافذة"),
    ("Stay on top of other windows", "البقاء فوق النوافذ"),
    ("While it is small", "عندما تكون النافذة صغيرة"),
    ("Theme", "الثيم"),
    ("Violet", "بنفسجي"),
    ("Blue", "أزرق"),
    ("Mint", "نعناعي"),
    ("Rose", "وردي"),
    ("Colors", "المظهر"),
    ("Light", "فاتح"),
    ("Dark", "داكن"),
    ("Shortcut", "الاختصار"),
    ("Press the new keys now, with Ctrl or Alt. Esc cancels", "اضغط الأزرار الجديدة الآن مع [Ctrl] أو [Alt]. للإلغاء اضغط [Esc]"),
    ("Click the keys to change them", "اضغط على الأزرار لتغييرها"),
    (
        "Another program uses these keys. Click to choose others",
        "برنامج آخر يستخدم هذه الأزرار، اضغط لاختيار غيرها",
    ),
    ("Press keys", "اضغط الأزرار"),
    ("How it works", "كيف يعمل"),
    ("Exit", "خروج"),
    ("Notice freezes by itself", "ملاحظة التجمد تلقائيًا"),
    ("Adds them to History quietly", "يضيفه إلى السجل بهدوء"),
    ("Notice short stutters", "ملاحظة التقطيع القصير"),
    ("Times the game, changes nothing in it", "يقيس استجابة اللعبة، ولا يغير فيها شيئًا"),
    ("Shortest stutter", "أقصر تقطيع"),
    ("In milliseconds", "بالملي ثانية"),
    ("Remember games", "تذكر الألعاب"),
    ("How long you played and how it went", "كم لعبت وكيف كان الأداء"),
    ("Check the ping", "قياس البنق"),
    ("Pings 1.1.1.1. Not your download speed", "يقيسه مع [1.1.1.1]، وليس سرعة التنزيل"),
    ("Tell me after a freeze", "نبهني بعد التجمد"),
    ("A small notice once you left the game", "تنبيه صغير بعد خروجك من اللعبة"),
    (
        "Works only with \"Notice freezes by itself\"",
        "يعمل فقط مع «ملاحظة التجمد تلقائيًا»",
    ),
    ("Warn when memory is full", "التحذير عند امتلاء الذاكرة"),
    ("Before it makes the PC slow", "قبل أن يبطئ الجهاز"),
    ("Warn about a hot graphics card", "التحذير من حرارة كرت الشاشة"),
    ("When it slows down. NVIDIA only", "عندما يبطئ بسببها، لكروت [NVIDIA] فقط"),
    ("Sum up after a game", "ملخص بعد اللعبة"),
    (
        "Time played, heat, freezes and stutters",
        "مدة اللعب والحرارة والتجمد والتقطيع",
    ),
    ("Sound", "الصوت"),
    ("Notices make a sound", "التنبيهات تصدر صوتًا"),
    ("All", "الكل"),
    ("Keep history", "مدة حفظ السجل"),
    ("Older ones are deleted", "يحذف ما هو أقدم"),
    ("Your files", "ملفاتك"),
    ("Freezes, reports, games and settings", "التجمدات والتقارير والألعاب والإعدادات"),
    (
        "The graphics card only got busy after the freeze began, so it is not the cause",
        "انشغل كرت الشاشة بعد بداية التجمد فقط، فليس هو السبب",
    ),
    ("Save the report", "حفظ التقرير"),
    ("A file on your desktop, only on this PC", "ملف على سطح المكتب، في جهازك فقط"),
    ("Save", "احفظ"),
    ("Clear history", "مسح السجل"),
    ("Freezes, reports and games", "التجمدات والتقارير والألعاب"),
    ("Clear", "امسح"),
    ("Everything stays on this PC", "كل شيء يبقى على هذا الجهاز"),
    ("Everything stays on this PC until you send it", "كل شيء يبقى على هذا الجهاز حتى ترسله أنت"),
    ("Send to the developer", "إرسال للمطور"),
    ("A report over the internet, to improve WhyLag?", "تقرير عبر الإنترنت لتحسين [WhyLag?]"),
    ("Send", "أرسل"),
    ("Sending...", "جارٍ الإرسال..."),
    ("Not sent. Check your internet and try again", "لم يرسل. تأكد من الإنترنت ثم حاول مجددًا"),
    ("You already sent several today. Try again tomorrow", "أرسلت عدة ملفات اليوم. حاول مجددًا غدًا"),
    (
        "Not sent. The inbox takes nothing right now, try again tomorrow",
        "لم يرسل. الصندوق لا يستقبل الآن، حاول مجددًا غدًا",
    ),
    (
        "Not sent. The inbox did not accept the report, save it instead",
        "لم يرسل. لم يقبل الصندوق التقرير، احفظه بدلًا من ذلك",
    ),
    (
        "Send a report of the last 30 days to the developer of WhyLag?",
        "هل تريد إرسال تقرير عن آخر 30 يومًا إلى مطور [WhyLag?]؟",
    ),
    (
        "It goes over the internet and helps to improve the program",
        "يرسل عبر الإنترنت، ويساعد في تطوير البرنامج وتحسينه",
    ),
    (
        "Your name and folders are not in it. Only the developer can read it, and it is deleted after 90 days",
        "ليس فيه اسمك ولا مجلداتك. لا يقرؤه إلا المطور، ويحذف بعد 90 يومًا",
    ),
    ("Look at it", "عرض الملف"),
    ("Cancel", "إلغاء"),
    // Messages, notices and the menu next to the clock
    ("What just happened?", "ماذا حدث الآن؟"),
    ("Live readings", "القراءات الآن"),
    ("Remove WhyLag? from this PC?", "هل تريد إزالة [WhyLag?] من هذا الجهاز؟"),
    (
        "Also delete your past freezes, games and settings?",
        "هل تريد أيضًا حذف سجل التجمدات والألعاب والإعدادات؟",
    ),
    ("WhyLag? was removed", "تمت إزالة [WhyLag?]"),
    ("WhyLag? could not be removed completely", "تعذرت إزالة [WhyLag?] بالكامل"),
    ("WhyLag? is still running. Exit it first", "ما زال [WhyLag?] يعمل، أغلقه أولًا"),
    ("WhyLag? could not be installed", "تعذر تثبيت [WhyLag?]"),
    ("The program was not found", "لم يتم العثور على البرنامج"),
    ("Windows did not say where programs go", "لم يحدد ويندوز مكان البرامج"),
    ("Windows did not say where the desktop is", "لم يحدد ويندوز مكان سطح المكتب"),
    (
        "Delete all past freezes, their reports and games?",
        "هل تريد حذف كل التجمدات السابقة وتقاريرها والألعاب؟",
    ),
    (
        "This saves a report as a file on your desktop. It stays on this PC, and nothing is sent",
        "سيحفظ التقرير كملف على سطح المكتب. يبقى في جهازك، ولا يرسل شيء",
    ),
    (
        "In it: past freezes and their reports, games, names of programs, and your processor, \
         memory, graphics card and Windows version",
        "فيه: التجمدات السابقة وتقاريرها، والألعاب، وأسماء البرامج، ونوع المعالج والذاكرة \
         وكرت الشاشة وإصدار ويندوز",
    ),
    ("Save it?", "هل تريد حفظه؟"),
    ("The file could not be saved", "تعذر حفظ الملف"),
    ("It slowed itself down", "خفض سرعته بنفسه"),
    ("Clean out dust and give the fans room", "نظف الغبار واترك مساحة للمراوح"),
    ("Click to see what happened", "اضغط لترى ما حدث"),
    ("Click to see the last one", "اضغط لترى آخرها"),
];

/// Texts with something in them that changes. The first that fits counts, so
/// the more exact ones come first.
const PATTERNS: &[(&str, &str)] = &[
    ("Sent, thank you! Its number is {}", "تم الإرسال، شكرًا لك! رقم الملف [{0}]"),
    ("Another build of version {}. Your history and settings stay", "نسخة أخرى من الإصدار {0}. يبقى سجلك وإعداداتك"),
    // Times
    ("{}, {n} seconds earlier", "{0}، قبلها بـ {1:ثانية:ثانيتين:ثوان:ثانية}"),
    ("Jan {n}, {n}", "{0} يناير، {1}"),
    ("Feb {n}, {n}", "{0} فبراير، {1}"),
    ("Mar {n}, {n}", "{0} مارس، {1}"),
    ("Apr {n}, {n}", "{0} أبريل، {1}"),
    ("May {n}, {n}", "{0} مايو، {1}"),
    ("Jun {n}, {n}", "{0} يونيو، {1}"),
    ("Jul {n}, {n}", "{0} يوليو، {1}"),
    ("Aug {n}, {n}", "{0} أغسطس، {1}"),
    ("Sep {n}, {n}", "{0} سبتمبر، {1}"),
    ("Oct {n}, {n}", "{0} أكتوبر، {1}"),
    ("Nov {n}, {n}", "{0} نوفمبر، {1}"),
    ("Dec {n}, {n}", "{0} ديسمبر، {1}"),
    ("Jan {n}", "{0} يناير"),
    ("Feb {n}", "{0} فبراير"),
    ("Mar {n}", "{0} مارس"),
    ("Apr {n}", "{0} أبريل"),
    ("May {n}", "{0} مايو"),
    ("Jun {n}", "{0} يونيو"),
    ("Jul {n}", "{0} يوليو"),
    ("Aug {n}", "{0} أغسطس"),
    ("Sep {n}", "{0} سبتمبر"),
    ("Oct {n}", "{0} أكتوبر"),
    ("Nov {n}", "{0} نوفمبر"),
    ("Dec {n}", "{0} ديسمبر"),
    (", {n} seconds ago", "، قبل {0:ثانية:ثانيتين:ثوان:ثانية}"),
    ("{n} seconds ago", "قبل {0:ثانية:ثانيتين:ثوان:ثانية}"),
    ("{n} seconds", "{0:ثانية:ثانيتين:ثوان:ثانية}"),
    ("{n} h {n} min", "{0:ساعة:ساعتان:ساعات:ساعة} و{1:دقيقة:دقيقتان:دقائق:دقيقة}"),
    ("{n} min in total", "{0:دقيقة:دقيقتان:دقائق:دقيقة} بالمجموع"),
    ("{n} min", "{0:دقيقة:دقيقتان:دقائق:دقيقة}"),
    ("{n} days", "{0:يوم:يومان:أيام:يومًا}"),
    ("{n} times in {n} min", "{0:مرة:مرتين:مرات:مرة} خلال {1:دقيقة:دقيقتين:دقائق:دقيقة}"),
    ("{n} times", "{0:مرة:مرتين:مرات:مرة}"),
    ("{n} in total", "{0} بالمجموع"),
    // Live
    ("Programs at {n}", "البرامج عند {0}"),
    (
        "Another program already uses {}. Choose a different shortcut in Settings",
        "برنامج آخر يستخدم {0}. اختر اختصارًا آخر من الإعدادات",
    ),
    ("Something froze? Press {} to see why", "تجمد شيء؟ اضغط {0} لتعرف السبب"),
    ("Press {} after a freeze", "اضغط {0} بعد التجمد"),
    ("{} peak", "{0} (الأعلى)"),
    ("peak {}", "الأعلى [{0}]"),
    (
        "From version {n} to {n}. Your history and settings stay",
        "من الإصدار [{0}] إلى [{1}]. سجلك وإعداداتك تبقى كما هي",
    ),
    (
        "Version {n}, only for you. No administrator needed",
        "الإصدار [{0}]، لحسابك فقط، ولا يحتاج صلاحيات المسؤول",
    ),
    ("Version {n} is here", "الإصدار [{0}] متوفر"),
    // Checkup
    ("{n} things to look at", "{0:شيء واحد:شيئان:أشياء:شيئًا} للمراجعة"),
    ("Drive {} is almost full", "القرص {0} شبه ممتلئ"),
    ("{}: has {n} GB free of {n}", "[{0}:] المتاح فيه [{1} GB] من [{2} GB]"),
    ("Free: {}", "المتاح: [{0}]"),
    ("Not restarted for {n} days", "لم يعد تشغيله منذ {0:يوم:يومين:أيام:يومًا}"),
    ("Restarted {n} days ago", "أعيد تشغيله قبل {0:يوم:يومين:أيام:يومًا}"),
    ("And {n} more for all users, often drivers", "وأيضًا {0:برنامج:برنامجان:برامج:برنامجًا} لكل المستخدمين، غالبًا تعريفات"),
    ("Start with Windows: {n}", "تبدأ مع ويندوز: {0}"),
    ("Turned off: {n}", "متوقفة: {0}"),
    ("For all users, often drivers: {n}", "لكل المستخدمين، غالبًا تعريفات: {0}"),
    ("{n} programs start with Windows", "يبدأ مع ويندوز {0:برنامج:برنامجان:برامج:برنامجًا}"),
    (
        "It needs {n} days of use to say. So far: {n}",
        "يحتاج {0:يوم:يومين:أيام:يومًا} من الاستخدام ليحكم. حتى الآن: {1}",
    ),
    (
        "Your {n} GB were almost full on {n} of {n} days",
        "ذاكرتك [{0} GB] كانت شبه ممتلئة في {1} من {2:يوم:يومين:أيام:يومًا}",
    ),
    (
        "It was fully busy {n}% of the time. Look under \"Why slow?\" for the reason",
        "كان مشغولًا بالكامل [{0}%] من الوقت. تجد السبب في «لماذا هو بطيء؟»",
    ),
    (
        "Memory and processor kept up on the last {n} days",
        "الذاكرة والمعالج كانا كافيين في آخر {0:يوم:يومين:أيام:يومًا}",
    ),
    ("And {n} more", "و{0} غيرها"),
    ("Memory {n} GB, processor {n}%", "الذاكرة [{0} GB]، المعالج [{1}%]"),
    ("Waiting for {}", "بانتظار إغلاق {0}"),
    ("{} is closed", "تم إغلاق {0}"),
    ("{} is still open", "{0} ما زال مفتوحًا"),
    ("{} still runs", "{0} ما زال يعمل"),
    ("{} could not be closed", "تعذر إغلاق {0}"),
    ("Close {}?", "هل تريد إغلاق {0}؟"),
    (
        "Free memory: {n} GB before, {n} GB now",
        "الذاكرة المتاحة: كانت [{0} GB]، والآن [{1} GB]",
    ),
    (
        "Processor: {n}% busy before, {n}% now",
        "المعالج: كان مشغولًا بنسبة [{0}%]، والآن [{1}%]",
    ),
    ("{} takes the most, {n} GB", "أكثر ما يستهلكها {0}، [{1} GB]"),
    (
        "{} keeps the processor busy, with {n}% on average",
        "{0} يشغل المعالج بمعدل [{1}%]",
    ),
    (
        "Files open slowly because {} reads and writes a lot",
        "الملفات تفتح ببطء لأن {0} يقرأ ويكتب كثيرًا",
    ),
    ("{} works all the time", "{0} يعمل طوال الوقت"),
    // Reports
    ("Biggest jump: {} up to {n}%", "أكبر ارتفاع: {0}، وصل [{1}%]"),
    ("{} up to {n}%", "{0} وصل [{1}%]"),
    ("up to {n} °C", "حتى [{0} °C]"),
    ("{n} times in the last 7 days", "{0:مرة:مرتين:مرات:مرة} في آخر 7 أيام"),
    ("Highest in the minute before {}", "الأعلى في الدقيقة التي سبقت {0}"),
    (
        "{} stopped responding for about {n} seconds and then closed{}",
        "توقف {0} عن الاستجابة حوالي {1:ثانية:ثانيتين:ثوان:ثانية} ثم أغلق{2}",
    ),
    (
        "{} stopped responding for about {n} seconds{}",
        "توقف {0} عن الاستجابة حوالي {1:ثانية:ثانيتين:ثوان:ثانية}{2}",
    ),
    (
        "The whole PC stalled for about {n} seconds{}",
        "توقف الجهاز كله حوالي {0:ثانية:ثانيتين:ثوان:ثانية}{1}",
    ),
    (
        "{} stuttered {n} times in the last minute, for up to {n} ms",
        "حدث تقطيع في {0} {1:مرة:مرتين:مرات:مرة} في الدقيقة الأخيرة، وصل إلى [{2} ms]",
    ),
    ("Windows noted that {} crashed in {}", "سجل ويندوز أن {0} انهار داخل {1}"),
    ("Windows noted that {} crashed", "سجل ويندوز أن {0} انهار"),
    ("{} and disk all looked normal", "{0}، القرص: كلها كانت طبيعية"),
    (
        "{} was keeping at least one CPU core busy meanwhile",
        "كان {0} يشغل نواة واحدة على الأقل من المعالج أثناء ذلك",
    ),
    ("Open {} again", "افتح {0} مرة أخرى"),
    ("Give {} a minute", "أعط {0} دقيقة"),
    (
        "If it goes on, try a frame rate limit or lower graphics settings in {}",
        "إذا استمر، جرب تحديد عدد الفريمات أو خفض إعدادات الرسوم في {0}",
    ),
    (
        "Nothing, if you were closing {}: programs can freeze for a moment while they close",
        "لا شيء، إذا كنت تغلق {0}، فالبرامج قد تتجمد لحظة أثناء إغلاقها",
    ),
    ("CPU was {n}% busy for {}", "كان المعالج مشغولًا بنسبة [{0}%] لمدة {1}"),
    (
        "The processor had a lot to do, but ran at only {n}% of its normal speed for {}",
        "كان المعالج مشغولًا، لكنه عمل بنسبة [{0}%] فقط من سرعته العادية لمدة {1}",
    ),
    ("{} alone used {n}%", "{0} وحده استهلك [{1}%]"),
    ("Let {} finish its work, or close it", "دع {0} ينهي عمله، أو أغلقه"),
    ("Let {} finish, or pause it", "دع {0} ينتهي، أو أوقفه مؤقتًا"),
    ("Memory was {n}% full{}", "امتلأت الذاكرة بنسبة [{0}%]{1}"),
    (
        "Windows almost ran out of memory it can promise to programs{}",
        "كادت الذاكرة التي يخصصها ويندوز للبرامج أن تنفد{0}",
    ),
    ("{} was using {n} of {n} GB", "كان {0} يستهلك [{1}] من [{2} GB]"),
    ("{} was using {n} GB", "كان {0} يستهلك [{1} GB]"),
    ("Close some tabs in {}", "أغلق بعض التبويبات في {0}"),
    (
        "Save your work, then restart {} to free its memory",
        "احفظ عملك، ثم أعد تشغيل {0} لتفريغ ذاكرته",
    ),
    ("Graphics card memory was full{}", "كانت ذاكرة كرت الشاشة ممتلئة{0}"),
    (
        "The graphics card was {n}% busy for {}",
        "كان كرت الشاشة مشغولًا بنسبة [{0}%] لمدة {1}",
    ),
    (
        "The graphics card was too hot and slowed itself down for {}, at up to {n} °C",
        "سخن كرت الشاشة وخفض سرعته لمدة {0}، ووصلت حرارته [{1} °C]",
    ),
    (
        "Try lower graphics settings or a frame rate limit in {}",
        "جرب خفض إعدادات الرسوم أو تحديد عدد الفريمات في {0}",
    ),
    ("Close {} while you play", "أغلق {0} أثناء اللعب"),
    ("The ping was high{}, up to {n} ms", "كان البنق مرتفعًا{0}، ووصل [{1} ms]"),
    ("The router stopped answering{}", "توقف الراوتر عن الاستجابة{0}"),
    ("The internet dropped{}, but your router was fine", "انقطع الإنترنت{0}، لكن الراوتر كان سليمًا"),
    ("The internet dropped{}", "انقطع الإنترنت{0}"),
    ("Disk {} stopped answering{}", "توقف القرص [{0}] عن الاستجابة{1}"),
    (
        "Disk {} was overloaded for {}, taking {n} ms per request",
        "كان على القرص [{0}] حمل زائد لمدة {1}، واستغرق كل طلب [{2} ms]",
    ),
    (
        "{} was reading and writing the most ({n} MB/s)",
        "كان {0} الأكثر قراءة وكتابة [({1} MB/s)]",
    ),
    ("{} used {n}%", "{0} استهلك [{1}%]"),
    (
        "Windows crashed with a blue screen, code {}",
        "انهار ويندوز بشاشة زرقاء، الرمز {0}",
    ),
    // History
    ("Only {}", "فقط {0}"),
    ("{} came up {n} times in the last 7 days", "تكرر {0} {1:مرة:مرتين:مرات:مرة} في آخر 7 أيام"),
    ("Mostly unknown. Last on {}", "غالبًا بلا سبب واضح. آخرها {0}"),
    ("Mostly: {}. Last on {}", "غالبًا: {0}. آخرها {1}"),
    ("{n} freezes", "{0:تجمد واحد:تجمدان:تجمدات:تجمدًا}"),
    ("stuttered {n} times", "تقطيع {0:مرة:مرتين:مرات:مرة}"),
    // Notices
    ("{} froze for about {n} seconds", "تجمد {0} حوالي {1:ثانية:ثانيتين:ثوان:ثانية}"),
    ("There were {n} freezes", "عدد التجمدات: {0}"),
    ("{} uses the most, {n} GB", "أكثر ما يستهلكها {0}، [{1} GB]"),
    ("The graphics card got too hot: {n} °C", "سخن كرت الشاشة كثيرًا: [{0} °C]"),
    ("WhyLag? ({}): noticed a freeze", "[WhyLag? ({0})]: لاحظ تجمدًا"),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Without the invisible marks.
    fn plain(text: &str) -> Option<String> {
        translate(text).map(|t| t.replace([OPEN, CLOSE], ""))
    }

    #[test]
    fn translates_whole_reports() {
        let say = |text: &str| plain(text).unwrap();
        assert_eq!(say("Copy report"), "انسخ التقرير");
        assert_eq!(
            say("CPU was 98% busy for 13 seconds, 5 seconds ago. a b.exe alone used 81%."),
            "كان المعالج مشغولًا بنسبة 98% لمدة 13 ثانية، قبل 5 ثوان. a b.exe وحده استهلك 81%."
        );
        assert_eq!(
            say("The processor had a lot to do, but ran at only 55% of its normal speed for 14 seconds, 5 seconds ago."),
            "كان المعالج مشغولًا، لكنه عمل بنسبة 55% فقط من سرعته العادية لمدة 14 ثانية، قبل 5 ثوان."
        );
        let tip = "Heat or saving power can cause this. Clean the dust out of the fans. On a laptop, plug in the charger.";
        assert!(!say(tip).contains(|c: char| c.is_ascii_alphabetic()));
        assert_eq!(
            say("game.exe stopped responding for about 2 seconds."),
            "توقف game.exe عن الاستجابة حوالي ثانيتين."
        );
        assert_eq!(
            say("CPU, memory, ping and disk all looked normal."),
            "المعالج، الذاكرة، البنق، القرص: كلها كانت طبيعية."
        );
        assert_eq!(say("2 h 5 min, up to 71 °C, 1 freeze, no stutter"), "ساعتان و5 دقائق، حتى 71 °C، تجمد واحد، بلا تقطيع");
        assert_eq!(say("Dec 26, 05:51"), "26 ديسمبر، 05:51");
    }

    #[test]
    fn names_stay_as_they_are() {
        for name in ["Google Chrome", "Windows desktop (dwm.exe)", "Dr. Mario", "a, b.exe", "100%", ""] {
            assert_eq!(plain(name), None, "{name}");
        }
    }

    #[test]
    fn every_translation_is_complete() {
        for (english, arabic) in FIXED.iter().chain(PATTERNS) {
            assert!(has_arabic(arabic), "{english}");
            assert!(!english.ends_with('.') || english.ends_with("..."), "{english}");
            assert_eq!(arabic.matches('[').count(), arabic.matches(']').count(), "{english}");
        }
        for (i, (english, _)) in FIXED.iter().enumerate() {
            assert!(!FIXED[..i].iter().any(|f| f.0 == *english), "twice: {english}");
        }
        for (english, arabic) in PATTERNS {
            assert!(english.contains('{'), "belongs to the fixed ones: {english}");
            for i in 0..english.matches('{').count() {
                let used = arabic.contains(&format!("{{{i}}}")) || arabic.contains(&format!("{{{i}:"));
                assert!(used, "{english}: {i}");
            }
        }
    }
}
