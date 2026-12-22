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


def speed():
    ask(".", 1)
    for text in ("Напиши функцию на Python, которая сортирует слова по длине, и объясни её.",
                 "Почему небо голубое?",
                 "Перепиши без изменений: " + "for i in range(10): print(i * 2)\n" * 8):
        t = ask(text)["timings"]
        extra = {k: v for k, v in t.items() if "draft" in k}
        print(f"  {t['predicted_per_second']:.1f} ток/с, прочитано {t['prompt_n']}, из кэша {t.get('cache_n')} {extra}", flush=True)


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
for n in (1, 2, 3):
    run(f"MTP {n}", mtp(n), speed)
run("сохранение", mtp(3), save)
run("после перезапуска", mtp(3), restore)
