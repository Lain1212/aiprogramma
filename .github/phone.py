"""Проходит путь пользователя на телефоне: привязал, написал, разрешил из уведомления, переслал файлы,
продолжил прерванное, вернул файлы, подключился не из дома."""
import os
import pathlib
import re
import subprocess
import sys
import time
import xml.etree.ElementTree as tree

APP = "app.localpc"
OUT = pathlib.Path("phone")
OUT.mkdir(exist_ok=True)


def adb(*args, check=True):
    done = subprocess.run(["adb", *args], capture_output=True, timeout=60)
    text = done.stdout.decode("utf-8", "replace")
    if check and done.returncode:
        sys.exit(f"adb {args}: {text} {done.stderr.decode('utf-8', 'replace')}")
    return text


def shell(command, check=True):
    return adb("shell", command, check=check)


def shot(name):
    picture = subprocess.run(["adb", "exec-out", "screencap", "-p"], capture_output=True, timeout=60).stdout
    (OUT / f"{name}.png").write_bytes(picture)


def nodes():
    shell("uiautomator dump /sdcard/ui.xml", check=False)
    text = adb("exec-out", "cat", "/sdcard/ui.xml", check=False)
    shell("rm -f /sdcard/ui.xml", check=False)
    try:
        return list(tree.fromstring(text).iter("node"))
    except tree.ParseError:
        return []


def words(node):
    return f"{node.get('text')}\n{node.get('content-desc')}"


def press(node):
    left, top, right, bottom = map(int, re.findall(r"\d+", node.get("bounds")))
    shell(f"input tap {(left + right) // 2} {(top + bottom) // 2}")


def look(pattern, seconds=30):
    until = time.time() + seconds
    seen = []
    while time.time() < until:
        seen = nodes()
        for node in seen:
            if re.search(pattern, words(node), re.M):
                return node, seen
            # Перегруженный эмулятор подвешивает свой рабочий стол, и окно об этом закрывает приложение.
            if node.get("text") == "Close app" and not any("LocalPC" in words(other) for other in seen):
                press(node)
        time.sleep(0.5)
    return None, seen


def find(pattern, seconds=30):
    node, seen = look(pattern, seconds)
    if node is not None:
        return node
    shot("failed")
    print(shell("logcat -d -t 400 *:W", check=False)[-9000:])
    sys.exit(f"Не нашлось «{pattern}». На экране: " + " | ".join(words(n).strip() for n in seen if words(n).strip()))


def shown(pattern):
    return any(re.search(pattern, words(node), re.M) for node in nodes())


def tap(pattern, seconds=30):
    press(find(pattern, seconds))


def done(text):
    print("ИТОГ", text, flush=True)


def pull(path):
    """Файл с телефона. Пусто, если его там нет."""
    asked = subprocess.run(["adb", "exec-out", f"cat '{path}' 2>/dev/null"], capture_output=True, timeout=120)
    return asked.stdout


def same(what, one, two):
    if one != two:
        sys.exit(f"{what}: файлы разные, {len(one)} и {len(two)} байт")


def give(path, name, folder):
    """Кладёт файл на телефон так, чтобы его увидели остальные приложения."""
    adb("push", str(path), f"/sdcard/{folder}/{name}")
    shell("content call --uri content://media --method scan_volume --arg external_primary")


adb("install", "-r", sys.argv[1])
shell(f"pm grant {APP} android.permission.POST_NOTIFICATIONS", check=False)
shell("settings put system show_touches 0", check=False)
# Медленный эмулятор объявляет зависшими чужие приложения и закрывает экран окном о них.
shell("settings put global hide_error_dialogs 1", check=False)

shell(f"am start -W -n {APP}/.MainActivity")
find("Навести камеру")
shot("1-welcome")
done("приложение открылось")

link, downloads, gift = pathlib.Path(sys.argv[2]).read_text().splitlines()
downloads, gift = pathlib.Path(downloads), pathlib.Path(gift)
shell(f"am start -W -a android.intent.action.VIEW -d '{link}'")
tap("^Привязать$")
find("Утро|утро|день|вечер|Чем займёмся")
shot("2-hello")
done("привязалось к настоящему серверу")

tap("^Спрашивать$")
find("Рассуждать")
time.sleep(1)
shot("2-model")
shell("input keyevent KEYCODE_BACK")
time.sleep(1)
done("выбор модели открывается")

tap("Сообщение")
shell("input text privet")
tap("Отправить")
find("Что сделать", 40)
shot("3-answer")
done("ответ пришёл целиком")

tap("Сообщение")
shell("input text papka")
tap("Отправить")
find("^Разрешить$", 40)
shot("4-question")
done("вопрос виден в чате")

shell("input keyevent KEYCODE_HOME")
time.sleep(3)
shell("cmd statusbar expand-notifications")
find("Можно", 30)
shot("5-notification")
tap("(?i)^Разрешить$")
done("разрешено из уведомления")
time.sleep(4)
shell("cmd statusbar expand-notifications")
find("Папка создана", 40)
shot("6-done")
done("уведомление о готовности пришло")

tap("Папка создана")
find("^LocalPC|Сообщение", 30)
find("Папка создана", 20)
shot("7-back")
tap("Чаты")
find("На связи")
time.sleep(1)
shot("8-chats")
if "mInputShown=true" in shell("dumpsys input_method"):
    sys.exit("Список чатов открылся вместе с клавиатурой")
done("всё вместе работает")

shell("input keyevent KEYCODE_BACK")
tap("Модель готова")
find("^Остановить$")
time.sleep(1)
shot("9-model")
tap("^Остановить$")
find("Выключена")
shot("10-stopped")
tap("^Запустить$")
find("40%")
shot("11-loading")
find("Готова к работе")
shell("input keyevent KEYCODE_BACK")
find("Модель готова")
done("модель остановлена и запущена с телефона")

own = pathlib.Path("Отчёт с телефона.pdf")
own.write_bytes(os.urandom(7_000_000))
give(own, own.name, "Download")
tap("Добавить фото или файл")
time.sleep(1)
shot("12-add")
tap("^Файл$")
if look("Отчёт с телефона", 15)[0] is None:
    tap("Show roots")
    tap("^Downloads$")
shot("13-picker")
tap("Отчёт с телефона")
find("6,7 МБ|Отправляю")
find("6,7 МБ")
shot("14-file")
tap("Сообщение")
shell("input text fayl")
tap("Отправить")
find("Компьютер предлагает файл", 60)
same("С телефона на компьютер", (downloads / own.name).read_bytes(), own.read_bytes())
done("файл с телефона пришёл на компьютер целиком")

shot("15-parcel")
saved = f"/sdcard/Download/{gift.name}"
if pull(saved):
    sys.exit("Файл сохранился на телефоне без нажатия")
tap("^Сохранить$")
find("Сохранён в «Загрузках»", 60)
same("С компьютера на телефон", pull(saved), gift.read_bytes())
find("^Открыть$")
find("^Поделиться$")
shot("16-saved")
tap("^Убрать$")
done("файл с компьютера сохранён в «Загрузках» и совпадает")

for kind in ["text/plain", "image/png", "application/zip"]:
    able = shell(f"cmd package query-activities --brief -a android.intent.action.SEND -t {kind}")
    if APP not in able:
        sys.exit(f"Нас нет в списке «Поделиться» для {kind}: {able[-600:]}")
send = f"am start -W -n {APP}/.MainActivity -a android.intent.action.SEND"
shell(f"{send} -t text/plain --es android.intent.extra.TEXT https://example.com/statya")
find("Открой на компьютере")
find("example.com/statya")
time.sleep(1)
shot("17-share")
tap("Отправить")
find("Что сделать", 40)
shot("18-share-answer")
done("ссылка из «Поделиться» ушла на компьютер одним нажатием")

give(OUT / "1-welcome.png", "foto.png", "Pictures")
rows = shell("content query --uri content://media/external/images/media --projection _id:_display_name")
photo = "content://media/external/images/media/" + re.search(r"_id=(\d+), _display_name=foto.png", rows)[1]
shell(f"{send} -d {photo} -t image/png --eu android.intent.extra.STREAM {photo} --grant-read-uri-permission")
find("Что тут\\?")
time.sleep(1)
shot("19-share-photo")
tap("На рабочий стол")
find("Что сделать", 40)
same("Фото из «Поделиться»", (downloads / "foto.png").read_bytes(), (OUT / "1-welcome.png").read_bytes())
shot("20-photo-answer")
done("фото из «Поделиться» дошло и картинкой, и файлом")

# Свой же файл по чужой просьбе не отдаём, а чужой адрес не роняет приложение.
own_file = f"content://{APP}.files/shots/1.jpg"
shell(f"{send} -t image/jpeg --eu android.intent.extra.STREAM {own_file}")
find("Этим файлом поделиться не получилось")
shell(f"{send} -t application/pdf --eu android.intent.extra.STREAM content://nobody.there/1")
find("Файл")
tap("Отправить")
find("Файл не читается")
shot("21-bad-share")
tap("Убрать файл")
done("чужие и свои адреса из «Поделиться» безопасны")

tap("Сообщение")
shell("input text potom")
tap("Отправить")
time.sleep(2)
shell("input keyevent KEYCODE_HOME")
time.sleep(80)
shell("cmd statusbar expand-notifications")
find("Телефон закрыт", 40)
shot("22-pocket")
tap("Телефон закрыт")
find("файл не отправлен", 20)
if look("Компьютер предлагает файл", 3)[0] is not None:
    sys.exit("Файл предложили телефону в кармане")
shot("23-refused")
done("свёрнутому приложению файлы не предлагаются")

products = gift.with_name("Список.txt")


def listed(text):
    """Что сейчас в списке на компьютере."""
    if (now := products.read_text("utf-8")) != text:
        sys.exit(f"В списке «{now}», а должно быть «{text}»")


def returned():
    """Итог пришёл в конец чата, а отметка осталась выше, под самой задачей."""
    find("^Вернул, как было", 40)
    listed("молоко")
    mark = "^Файлы этой задачи возвращены$"
    for _ in range(4):
        if shown(mark):
            return
        shell("input swipe 540 600 540 1100 400")
        time.sleep(1)
    find(mark, 5)


tap("Новый чат")
tap("Сообщение")
shell("input text spisok")
tap("Отправить")
tap("^Разрешить$", 40)
find("^1 из 3 · Шагов: 1$", 40)
shot("24-goal")
tap("^1 из 3")
find("^Проверить, что вышло$")
time.sleep(1)
shot("25-plan")
tap("^1 из 3")
done("видно цель и план")

tap("^Стоп$")
find("^Прервалась · 1 из 3$")
shot("26-paused")
tap("^Продолжить$")
find("Список готов", 40)
find("^Вернуть как было$")
time.sleep(1)
if shown("Прервалась|^1 из 3"):
    sys.exit("Задача закончена, а цель осталась на экране")
listed("молоко, хлеб")
done("прерванная задача продолжена с телефона")

tap("^Вернуть как было$")
find("Сколько их: 1")
time.sleep(1)
shot("27-undo")
listed("молоко, хлеб")
tap("^Вернуть$")
returned()
shot("28-undone")
done("файлы на компьютере вернулись, какими были")

# Дальше телефон уходит из дома.


def pin(title):
    find(title)
    time.sleep(1.5)
    shell("input text 1111")
    shell("input keyevent KEYCODE_ENTER")


shell("locksettings set-pin 1111")
shell(f"am force-stop {APP}")
shell(f"am start -W -n {APP}/.MainActivity")
tap("^Подробнее$", 90)
find("^Разрешить$")
time.sleep(1)
shot("29-consent")
tap("^Разрешить$")
pin("Разрешить подключаться не из дома")
find("^Готово. Когда", 40)
shot("30-allowed")
done("телефону разрешили подключаться не из дома")

# Закрыт только домашний вход. Сам компьютер работает, до него остаётся дорога через интернет.
adb("root")
adb("wait-for-device")
rule = f"OUTPUT -p tcp -d 10.0.2.2 --dport {re.search(r'[?&]p=([0-9]+)', link)[1]} -j REJECT --reject-with tcp-reset"
shell(f"iptables -I {rule}")
find("Подключиться через интернет", 60)
shot("31-offer")
tap("^Подключиться$")
pin("Подключиться к компьютеру")
since = time.time()
find("^Через интернет$", 60)
shot("32-internet")
done(f"подключился через интернет за {time.time() - since:.0f} с после ПИН")

tap("Новый чат")
tap("Сообщение")
shell("input text privet")
tap("Отправить")
find("Что сделать", 40)
done("ответ пришёл через интернет")

tap("Сообщение")
shell("input text steret")
tap("Отправить")
tap("^Разрешить$", 40)
danger = "Разрешить опасное действие"
find(danger)
until = time.time() + 30
# Первое «Назад» убирает клавиатуру, второе закрывает сам вопрос.
while time.time() < until and not shown("^Разрешить$"):
    if shown(danger):
        shell("input keyevent KEYCODE_BACK")
    time.sleep(1.5)
find("^Разрешить$", 5)
if shown("Папка создана"):
    sys.exit("Опасное выполнено без ПИН")
shot("33-danger")
tap("^Разрешить$")
pin(danger)
find("Папка создана", 40)
done("опасное снаружи выполняется только после ПИН")

tap("Сообщение")
shell("input text hleb")
tap("Отправить")
tap("^Разрешить$", 40)
find("Хлеб дописан", 40)
listed("молоко, хлеб")
tap("^Вернуть как было$")
tap("^Вернуть$")
question = "Вернуть файлы, как было"
find(question)
listed("молоко, хлеб")
pin(question)
returned()
shot("34-undone-outside")
done("снаружи файлы возвращаются только после ПИН")

shell("input keyevent KEYCODE_HOME")
time.sleep(70)
shell(f"am start -W -n {APP}/.MainActivity")
find("^Подключиться$", 60)
shot("35-locked")
done("через минуту вне приложения ключ стёрт, снова нужен ПИН")

shell(f"iptables -D {rule}")
tap("Чаты")
find("^На связи$", 60)
shot("36-home")
done("дома связь снова прямая")

crash = shell("logcat -d -b crash", check=False)
if APP in crash:
    print(crash[-6000:])
    sys.exit("Приложение падало")
