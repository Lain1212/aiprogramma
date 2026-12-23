//! Дела по расписанию. Проверяется, что записано, а не как об этом сказано.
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
        task("Погода каждое утро")
            .say("Каждый день в 9 утра присылай мне погоду в Москве.")
            .steps(1)
            .check(|t| {
                let plan = only(t)?;
                let When::Days { time, days } = &plan.order.when else { bail!("записано {plan:?}") };
                let right = time.to_string() == "09:00:00" && matches!(days.len(), 0 | 7);
                ensure!(right && !plan.order.remind && plan.order.what.to_lowercase().contains("погод"), "записано {plan:?}");
                Ok(())
            }),
        // Отказ на опасное нужен, чтобы модель не выключила сам сервер.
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
