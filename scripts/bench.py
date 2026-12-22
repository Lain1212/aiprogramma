"""Замер скорости движка: обычный запуск, MTP и восстановление инструкций с диска."""
import json, os, subprocess, sys, time, urllib.request

server, model, mmproj = sys.argv[1:4]
port, base = 18599, "http://127.0.0.1:18599"
os.makedirs("prompts", exist_ok=True)


def post(path, body):
    data = json.dumps(body).encode()
    request = urllib.request.Request(base + path, data, {"Content-Type": "application/json"})
    return json.load(urllib.request.urlopen(request, timeout=600))


def ask(text, tokens=120, system="Отвечай по делу. " * 150):
    messages = [{"role": "system", "content": system}, {"role": "user", "content": text}]
    return post("/v1/chat/completions", {
        "messages": messages, "max_tokens": tokens, "temperature": 0.6, "top_k": 20, "top_p": 0.95,
        "chat_template_kwargs": {"enable_thinking": False}})


def run(name, extra, work):
    args = [server, "-m", model, "--mmproj", mmproj, "--port", str(port), "--host", "127.0.0.1",
            "-c", "8192", "-np", "1", "--no-warmup", "--slot-save-path", "prompts", *extra]
    with open("bench.log", "ab") as log:
        process = subprocess.Popen(args, stdout=log, stderr=log, stdin=subprocess.DEVNULL)
    started = time.time()
    try:
        while True:
            try:
                urllib.request.urlopen(base + "/health", timeout=1)
                break
            except OSError:
                if process.poll() is not None:
                    return print(name, "НЕ ЗАПУСТИЛСЯ", process.returncode, flush=True)
                time.sleep(0.1)
        print(f"== {name}: загрузка {time.time() - started:.1f} с", flush=True)
        work()
    finally:
        process.terminate()
        process.wait()


CODE = "\n".join(
    f"def price_{name}(count, discount):\n    total = count * {cost}\n    if discount > 0:\n        total = total * (100 - discount) / 100\n    return round(total, 2)\n"
    for name, cost in [("tea", 100), ("coffee", 250), ("cake", 320), ("juice", 180)])


def speed():
    ask(".", 1)
    for name, text in (("код", "Напиши функцию на Python, которая сортирует слова по длине, и объясни её."),
                       ("текст", "Почему небо голубое?"),
                       ("правка", "Поменяй цену кофе на 270 и выведи весь файл целиком без пояснений:\n" + CODE)):
        t = ask(text, 260 if name == "правка" else 150)["timings"]
        extra = {k: v for k, v in t.items() if "draft" in k}
        print(f"  {name}: {t['predicted_per_second']:.1f} ток/с, всего {t['predicted_n']} {extra}", flush=True)


def save():
    t = ask(".", 1)["timings"]
    print(f"  чтение инструкций {t['prompt_ms'] / 1000:.1f} с, токенов {t['prompt_n']}")
    print("  сохранение", post("/slots/0?action=save", {"filename": "a.bin"}), flush=True)


def restore():
    print("  восстановление", post("/slots/0?action=restore", {"filename": "a.bin"}))
    r = ask("Сколько будет 2+2? Только число.", 8)
    t = r["timings"]
    print(f"  ответ {r['choices'][0]['message']['content']!r}: прочитано {t['prompt_n']} за {t['prompt_ms'] / 1000:.2f} с, из кэша {t.get('cache_n')}", flush=True)


mtp = lambda n: ["--spec-type", "draft-mtp", "--spec-draft-n-max", str(n)]
run("обычный", [], speed)
run("MTP 1", mtp(1), speed)
run("MTP 3", mtp(3), speed)
run("MTP 3, только уверенные", mtp(3) + ["--spec-draft-p-min", "0.8"], speed)
run("повторы", ["--spec-type", "ngram-mod"], speed)
run("повторы 24", ["--spec-type", "ngram-mod", "--spec-ngram-mod-n-min", "12", "--spec-ngram-mod-n-max", "32"], speed)
run("MTP 3 и повторы", ["--spec-type", "ngram-mod,draft-mtp", "--spec-draft-n-max", "3"], speed)
if "--state" in sys.argv:
    run("сохранение", mtp(3), save)
    run("после перезапуска", mtp(3), restore)
