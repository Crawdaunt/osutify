pub fn tr<'a>(lang: &str, key: &'a str) -> &'a str {
    let idx = match lang {
        "en" => 1,
        "ja" => 2,
        _ => 0,
    };
    if idx == 0 {
        return key;
    }
    let pair: Option<(&str, &str)> = match key {
        "Назад" => Some(("Previous", "前の曲")),
        "Играть" => Some(("Play", "再生")),
        "Пауза" => Some(("Pause", "一時停止")),
        "Дальше" => Some(("Next", "次の曲")),
        "HT   ×0,75" => Some(("HT   ×0.75", "HT   0.75倍速")),
        "Обычная   ×1" => Some(("Normal   ×1", "通常   ×1")),
        "DT   ×1,5" => Some(("DT   ×1.5", "DT   1.5倍速")),
        "NC   ×1,5" => Some(("NC   ×1.5", "NC   1.5倍速")),
        "Библиотека" => Some(("Library", "ライブラリ")),
        "Мини-плеер" => Some(("Mini player", "ミニプレイヤー")),
        "Скрыть с панели задач" => Some(("Hide from taskbar", "タスクバーから隠す")),
        "Показать на панели задач" => Some(("Show on taskbar", "タスクバーに表示")),
        "Оставить только капсулу" => Some(("Capsule only", "カプセルのみ")),
        "Выход" => Some(("Quit", "終了")),
        "Папка Songs или папка с client.realm" => Some((
            "Songs or client.realm folder",
            "Songs または client.realm のフォルダー",
        )),
        "Фон мини-плеера" => Some(("Mini player background", "ミニプレイヤーの背景")),
        "Изображения" => Some(("Images", "画像")),
        "Сохранить оригинал" => Some(("Save original", "元の画像を保存")),
        "Импорт карты" => Some(("Import a beatmap", "ビートマップを読み込む")),
        _ => None,
    };
    match (pair, idx) {
        (Some((en, _)), 1) => en,
        (Some((_, ja)), 2) => ja,
        _ => key,
    }
}
