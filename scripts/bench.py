"""Как часто модель путает буквы в незнакомом названии при разной температуре."""
import json, re, subprocess, sys, time, urllib.request

server, model = sys.argv[1:3]
TOOLS = [{"type": "function", "function": {"name": n, "description": d, "parameters": {
    "type": "object", "properties": p, "required": list(p)}}} for n, d, p in [
    ("run_command", "Выполнить команду PowerShell и получить вывод", {"command": {"type": "string"}}),
    ("write_file", "Создать файл или полностью заменить его содержимое. Нужные папки создаются сами",
     {"path": {"type": "string"}, "content": {"type": "string"}}),
]]
SYSTEM = ("Ты помощник, который живёт на компьютере пользователя. Отвечай на языке пользователя, просто и по делу.\n"
          "Рабочая папка C:\\Users\\Лёша\\Desktop.\n- Файлы и папки делай файловыми инструментами.\n")
NAMES = ["СИСЮЛИ", "ХРЮНДЕЛЬ", "Бабайки2", "ЩЮКА-ТЭЦ"]
log = open("bench.log", "w")
process = subprocess.Popen([server, "-m", model, "--port", "8091", "--ctx-size", "4096", "--parallel", "1"],
                           stdout=log, stderr=log)
def post(body):
    request = urllib.request.Request("http://127.0.0.1:8091/v1/chat/completions", json.dumps(body).encode(),
                                     {"Content-Type": "application/json"})
    return json.load(urllib.request.urlopen(request, timeout=300))
for _ in range(300):
    try:
        urllib.request.urlopen("http://127.0.0.1:8091/health", timeout=2)
        break
    except Exception:
        time.sleep(1)
for temperature, top_p, top_k in [(0.6, 0.95, 20), (0.3, 0.9, 20), (0.1, 0.9, 20)]:
    good, total, bad = 0, 0, []
    start = time.time()
    for name in NAMES:
        for seed in range(6):
            reply = post({"messages": [{"role": "system", "content": SYSTEM}, {"role": "user", "content":
                          f"Создай на рабочем столе папку {name} и в ней файл {name}.txt с текстом {name}."}],
                          "tools": TOOLS, "temperature": temperature, "top_p": top_p, "top_k": top_k,
                          "seed": seed, "max_tokens": 160, "chat_template_kwargs": {"enable_thinking": False}})
            message = reply["choices"][0]["message"]
            text = json.dumps(message.get("tool_calls") or message.get("content"), ensure_ascii=False)
            words = re.findall(r"[А-Яа-яЁё][А-Яа-яЁё0-9-]{4,}", text)
            words = [w for w in words if w not in ("Лёша",) and w[0] == name[0]]
            total += 1
            if words and all(w == name for w in words):
                good += 1
            else:
                bad.append(text[:140])
    print(f"температура {temperature}: верно {good} из {total}, {time.time() - start:.0f} с", flush=True)
    for line in bad[:6]:
        print("   ", line)
process.terminate()
