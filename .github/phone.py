"""Проходит путь пользователя на телефоне: привязал, написал, разрешил из уведомления."""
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


def find(pattern, seconds=30):
    until = time.time() + seconds
    seen = []
    while time.time() < until:
        seen = nodes()
        for node in seen:
            if re.search(pattern, words(node), re.M):
                return node
        time.sleep(0.5)
    shot("failed")
    print(shell("logcat -d -t 400 *:W", check=False)[-9000:])
    sys.exit(f"Не нашлось «{pattern}». На экране: " + " | ".join(words(n).strip() for n in seen if words(n).strip()))


def tap(pattern, seconds=30):
    left, top, right, bottom = map(int, re.findall(r"\d+", find(pattern, seconds).get("bounds")))
    shell(f"input tap {(left + right) // 2} {(top + bottom) // 2}")


def done(text):
    print("ИТОГ", text, flush=True)


adb("install", "-r", sys.argv[1])
shell(f"pm grant {APP} android.permission.POST_NOTIFICATIONS", check=False)
shell("settings put system show_touches 0", check=False)

shell(f"am start -W -n {APP}/.MainActivity")
find("Навести камеру")
shot("1-welcome")
done("приложение открылось")

link = pathlib.Path(sys.argv[2]).read_text()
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

crash = shell("logcat -d -b crash", check=False)
if APP in crash:
    print(crash[-6000:])
    sys.exit("Приложение падало")
