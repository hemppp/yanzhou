//! 外观设置页的两个区块：背景图 / 完成提示音。
//!
//! 单独成文件：`appearance/mod.rs` 里是纯逻辑（读写 + 应用 + 播放），
//! 这里只放 UI，便于设置页复用与后续扩展。

use leptos::prelude::*;

use crate::components::{push_toast, ToastKind};

use super::{
    play_done_sound, read_file_as_data_url, read_sound, read_wallpaper, selected_file,
    write_sound, write_wallpaper, SoundPrefs, Wallpaper,
};

/// 自定义背景图：上传图片 + 模糊 / 遮罩滑块 + 启用开关。
#[component]
pub fn WallpaperSection() -> impl IntoView {
    let wallpaper = RwSignal::new(read_wallpaper());
    let error = RwSignal::new(None::<String>);

    let save = move |next: Wallpaper| {
        write_wallpaper(&next);
        wallpaper.set(read_wallpaper());
    };

    let on_file = move |event: web_sys::Event| {
        let Some(file) = selected_file(&event) else {
            return;
        };
        error.set(None);
        let name = file.name();
        read_file_as_data_url(&file, "image/", move |result| match result {
            Ok(data) => {
                let mut next = read_wallpaper();
                next.image = data;
                next.enabled = true;
                write_wallpaper(&next);
                wallpaper.set(read_wallpaper());
                push_toast(ToastKind::Success, format!("背景已设为 {name}"));
            }
            Err(message) => error.set(Some(message)),
        });
    };

    view! {
        <section class="nm-card mt-6 p-6">
            <h2 class="nm-section-title">"背景图"</h2>
            <p class="mb-4 text-[11px] leading-relaxed" style="color: hsl(var(--muted-foreground))">
                "上传一张图片铺在整个应用背后，可调模糊与遮罩。图片存在本机，不上传服务器。"
            </p>

            <div class="flex flex-wrap items-center gap-2">
                <label class="nm-btn-mist-soft inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-3 py-1.5 text-[12px]">
                    "选择图片"
                    <input type="file" accept="image/*" class="hidden" on:change=on_file/>
                </label>
                <Show when=move || !wallpaper.get().image.is_empty()>
                    <button
                        type="button"
                        class="rounded-lg border px-3 py-1.5 text-[12px]"
                        on:click=move |_| {
                            let mut next = read_wallpaper();
                            next.image = String::new();
                            next.enabled = false;
                            save(next);
                        }
                    >
                        "移除背景"
                    </button>
                </Show>
                <label class="ml-auto flex items-center gap-1.5 text-[12px]">
                    <input
                        type="checkbox"
                        prop:checked=move || wallpaper.get().enabled
                        on:change=move |event| {
                            let mut next = read_wallpaper();
                            next.enabled = event_target_checked(&event);
                            save(next);
                        }
                    />
                    "启用"
                </label>
            </div>

            <Show when=move || error.get().is_some()>
                <div class="mt-2 rounded-md border border-destructive/40 bg-destructive/10 px-2 py-1.5 text-[11px] text-destructive">
                    {move || error.get().unwrap_or_default()}
                </div>
            </Show>

            <div class="mt-4 grid gap-4 sm:grid-cols-2">
                <div>
                    <label class="nm-label">"模糊"</label>
                    <input
                        type="range"
                        min="0"
                        max="20"
                        class="mt-1.5 w-full"
                        prop:value=move || wallpaper.get().blur.to_string()
                        on:input=move |event| {
                            let value = event_target_value(&event).parse::<u32>().unwrap_or(0);
                            let mut next = read_wallpaper();
                            next.blur = value;
                            save(next);
                        }
                    />
                </div>
                <div>
                    <label class="nm-label">"遮罩"</label>
                    <input
                        type="range"
                        min="0"
                        max="80"
                        class="mt-1.5 w-full"
                        prop:value=move || wallpaper.get().dim.to_string()
                        on:input=move |event| {
                            let value = event_target_value(&event).parse::<u32>().unwrap_or(0);
                            let mut next = read_wallpaper();
                            next.dim = value;
                            save(next);
                        }
                    />
                </div>
            </div>
        </section>
    }
}

/// 完成提示音：启用开关 + 上传自定义音频 + 试听。
#[component]
pub fn SoundSection() -> impl IntoView {
    let prefs = RwSignal::new(read_sound());
    let error = RwSignal::new(None::<String>);

    let on_file = move |event: web_sys::Event| {
        let Some(file) = selected_file(&event) else {
            return;
        };
        error.set(None);
        let name = file.name();
        read_file_as_data_url(&file, "audio/", move |result| match result {
            Ok(data) => {
                let mut next: SoundPrefs = read_sound();
                next.src = data;
                next.enabled = true;
                write_sound(&next);
                prefs.set(read_sound());
                push_toast(ToastKind::Success, format!("提示音已设为 {name}"));
            }
            Err(message) => error.set(Some(message)),
        });
    };

    view! {
        <section class="nm-card mt-6 p-6">
            <h2 class="nm-section-title">"完成提示音"</h2>
            <p class="mb-4 text-[11px] leading-relaxed" style="color: hsl(var(--muted-foreground))">
                "AI 对话生成结束时播放。默认是内置合成音，也可以换成自己的音频文件（本机保存）。"
            </p>

            <div class="flex flex-wrap items-center gap-2">
                <label class="flex items-center gap-1.5 text-[12px]">
                    <input
                        type="checkbox"
                        prop:checked=move || prefs.get().enabled
                        on:change=move |event| {
                            let mut next = read_sound();
                            next.enabled = event_target_checked(&event);
                            write_sound(&next);
                            prefs.set(read_sound());
                        }
                    />
                    "启用提示音"
                </label>
                <button
                    type="button"
                    class="rounded-lg border px-3 py-1.5 text-[12px]"
                    on:click=move |_| play_done_sound()
                >
                    "试听"
                </button>
                <label class="nm-btn-mist-soft inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-3 py-1.5 text-[12px]">
                    "上传音频"
                    <input type="file" accept="audio/*" class="hidden" on:change=on_file/>
                </label>
                <Show when=move || !prefs.get().src.is_empty()>
                    <button
                        type="button"
                        class="rounded-lg border px-3 py-1.5 text-[12px]"
                        on:click=move |_| {
                            let mut next = read_sound();
                            next.src = String::new();
                            write_sound(&next);
                            prefs.set(read_sound());
                        }
                    >
                        "恢复内置音"
                    </button>
                </Show>
            </div>

            <Show when=move || error.get().is_some()>
                <div class="mt-2 rounded-md border border-destructive/40 bg-destructive/10 px-2 py-1.5 text-[11px] text-destructive">
                    {move || error.get().unwrap_or_default()}
                </div>
            </Show>

            <p class="mt-3 text-[10px]" style="color: hsl(var(--muted-foreground))">
                {move || if prefs.get().src.is_empty() { "当前：内置合成音（C5 → E♭5）" } else { "当前：自定义音频" }}
            </p>
        </section>
    }
}

fn event_target_checked(event: &web_sys::Event) -> bool {
    use wasm_bindgen::JsCast;
    event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
        .map(|input| input.checked())
        .unwrap_or(false)
}
