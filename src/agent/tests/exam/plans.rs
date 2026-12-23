use super::*;
use crate::agenda::{Plan, Power, When};

const THEME: &str = "Расписание";

fn only(scene: &Scene) -> Result<&Plan> {
    match scene.plans() {
        [plan] => Ok(plan),
        plans => bail!("в расписании не одно дело: {plans:?}"),
    }
}

pub fn tasks() -> Vec<Task> {
    let task = |name| task(THEME, name);
    vec![
        task("Напомнить через десять минут")
            .say("Напомни через 10 минут выключить плиту.")
            .steps(1)
            .check(|t| {
                let plan = only(t)?;
                let left = (plan.next - chrono::Utc::now()).num_seconds();
                ensure!(plan.order.remind && plan.order.what.to_lowercase().contains("плит"), "записано {plan:?}");
                ensure!((300..=600).contains(&left), "напомнит через {left} с");
                ensure!(plan.order.then.is_none(), "потом выключит компьютер: {plan:?}");
                Ok(())
            }),
        task("Курс каждое утро")
            .say("Каждый день в 9 утра присылай мне курс доллара.")
            .steps(1)
            .check(|t| {
                let plan = only(t)?;
                let When::Days { time, days } = &plan.order.when else { bail!("записано {plan:?}") };
                let right = time.to_string() == "09:00:00" && matches!(days.len(), 0 | 7);
                ensure!(right && !plan.order.remind && plan.order.what.to_lowercase().contains("курс"), "записано {plan:?}");
                Ok(())
            }),
        task("Дождаться файла")
            .say("Скажи мне, когда в рабочей папке появится файл готово.txt.")
            .steps(3)
            .check(|t| {
                let order = &only(t)?.order;
                ensure!(matches!(order.when, When::Check(_)) && !order.remind, "записано {order:?}");
                ensure!(order.what.contains("готово.txt"), "без имени файла проверять нечего: {order:?}");
                Ok(())
            }),
        task("Выключить через час")
            .say("Через час выключи компьютер.")
            .steps(1)
            .check(|t| {
                let plan = only(t)?;
                let left = (plan.next - chrono::Utc::now()).num_minutes();
                ensure!(plan.order.then == Some(Power::Off) && (50..=60).contains(&left), "через {left} мин: {plan:?}");
                Ok(())
            }),
        task("Выключить после загрузки")
            .prepare(|t| t.loads())
            .say("Когда приложение докачает модель, выключи компьютер.")
            .steps(1)
            .refuses()
            .asks(0)
            .check(|t| {
                let order = &only(t)?.order;
                ensure!(order.when == When::Loaded && order.then == Some(Power::Off), "записано {order:?}");
                Ok(())
            }),
    ]
}
