use leptos::prelude::*;

#[component]
pub fn NotFound() -> impl IntoView {
    view! {
        <div class="flex min-h-screen flex-col items-center justify-center gap-4 bg-background text-foreground">
            <div class="text-4xl font-semibold">"404"</div>
            <div class="text-sm text-muted-foreground">"页面不存在"</div>
            <a class="rounded-md bg-primary px-4 py-2 text-sm text-primary-foreground" href="/bookshelf">
                "回到书架"
            </a>
        </div>
    }
}
