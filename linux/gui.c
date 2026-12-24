// klacko-gui — the Klacko settings window for Linux: a pixel clone of the macOS window
// (src/ThockApp.swift: Theme, SquareSliderCell, KeyboardLogo, SettingsWindowController.build,
// About). Frameless black window, own [i] and [x] buttons, Esc closes, drag anywhere to move.
// Everything custom (checkbox, slider, logo, buttons, popups) is cairo-drawn so no desktop
// theme can restyle it.
//
// Thin: every action runs the `klacko` binary found next to this one via GSubprocess, async
// for anything slow. No settings or pack logic is duplicated. Closing the window leaves the
// sound running; "quit Klacko" stops the engine and exits. Single instance via GtkApplication
// (id io.github.leotawee.klacko): a second launch raises the window; focus refreshes state.
#define _GNU_SOURCE
#include <gtk/gtk.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define GAPP "io.github.leotawee.klacko"
#define WIN_W 420
#define PAD 24 // the macOS stack's edge insets
#define MONO "DejaVu Sans Mono"

// Theme (src/ThockApp.swift).
#define FG 1.0, 1.0, 1.0
#define DIM 0.55, 0.55, 0.55
#define LINE 0.25, 0.25, 0.25
#define EDGE 0.4, 0.4, 0.4

#define MAX_PACKS 64

static char cli[PATH_MAX]; // the klacko binary next to this one
static GtkWidget *win, *area, *about;
static bool enabled = true, running, updating, downloading, tried_start, login_on;
static int volume = 40, volume_drag = -1;
static char pack_folder[256], pack_shown[256];
static int npacks;
static char newest[64];
static char notice[256];
static unsigned spin, logo_tick;
static char online_folder[32][64], online_title[32][64];
static int n_online;
static char inst_folder[MAX_PACKS][256], inst_title[MAX_PACKS][256];
static int n_installed;
static bool hover_info, hover_close;

static int notice_extra(void);
static void refresh(void);

static void say(const char *text) {
    snprintf(notice, sizeof notice, "%s", text);
    // The notice is its own wrapped row: the window grows with it and never widens (macOS fit()).
    if (win) gtk_window_resize(GTK_WINDOW(win), WIN_W, 400 + notice_extra());
}

// ---- subprocess jobs ---------------------------------------------------------------

typedef void (*JobDone)(int rc, const char *out, gpointer data);

typedef struct {
    GSubprocess *sp;
    JobDone done;
    gpointer data;
} Job;

static void job_cb(GObject *src, GAsyncResult *res, gpointer p) {
    Job *job = p;
    GError *err = NULL;
    char *out = NULL;
    g_subprocess_communicate_utf8_finish(G_SUBPROCESS(src), res, &out, NULL, &err); // stderr is merged
    int rc = err ? -1 : g_subprocess_get_exit_status(job->sp);
    job->done(rc, err ? err->message : out ? out : "", job->data);
    if (err) g_error_free(err);
    g_free(out);
    g_object_unref(job->sp);
    g_free(job);
}

// Runs argv async; `done` fires on the GTK main loop with stdout+stderr merged. The first
// element is replaced with the klacko binary next to the GUI, so ~/.local/bin may be off PATH.
static void run_argv(char *const argv[], JobDone done, gpointer data) {
    GError *err = NULL;
    const char *vec[16] = {cli};
    for (int i = 1; argv[i] && i < 15; i++) vec[i] = argv[i];
    GSubprocess *sp = g_subprocess_newv(vec,
                                        G_SUBPROCESS_FLAGS_STDOUT_PIPE | G_SUBPROCESS_FLAGS_STDERR_MERGE, &err);
    if (!sp) {
        done(-1, err ? err->message : "cannot run the klacko binary", data);
        g_clear_error(&err);
        return;
    }
    Job *job = g_new(Job, 1);
    job->sp = sp, job->done = done, job->data = data;
    g_subprocess_communicate_utf8_async(sp, NULL, NULL, job_cb, job);
}

static void first_line(const char *out, char *dst, size_t cap) {
    dst[0] = 0;
    if (out && *out) sscanf(out, "%199[^\n]", dst);
    (void)cap;
}

// ---- actions ----------------------------------------------------------------------

static void on_installed_list(int rc, const char *out, gpointer data) {
    (void)data;
    if (rc != 0) return;
    n_installed = 0;
    const char *p = out;
    while (p && *p && n_installed < MAX_PACKS) {
        char folder[256] = "", title[256] = "";
        // Lines are "* folder title" or "  folder title"; the title is absent for folders
        // that are not click<N> downloads, where the folder itself is the name.
        if (sscanf(p, "* %255s %255[^\n]", folder, title) >= 1 ||
            sscanf(p, "  %255s %255[^\n]", folder, title) >= 1) {
            snprintf(inst_folder[n_installed], sizeof inst_folder[0], "%s", folder);
            snprintf(inst_title[n_installed], sizeof inst_title[0], "%s", title);
            n_installed++;
        }
        const char *eol = strchr(p, '\n');
        if (!eol) break;
        p = eol + 1;
    }
    gtk_widget_queue_draw(area);
}

static void on_start_report(int rc, const char *out, gpointer data) {
    (void)data;
    char line[200] = "";
    first_line(out, line, sizeof line);
    if (rc != 0 && line[0]) say(line);
    refresh();
}

static void on_status(int rc, const char *out, gpointer data) {
    (void)data;
    if (rc != 0) return;
    char value[256] = "";
    const char *keys[] = {"enabled", "running", "volume", "pack", "packs", "login"};
    for (int i = 0; i < 6; i++) {
        const char *line = strstr(out, keys[i]);
        if (!line || line[strlen(keys[i])] != '=') continue;
        const char *v = line + strlen(keys[i]) + 1;
        size_t len = strcspn(v, "\n");
        if (len >= sizeof value) len = sizeof value - 1;
        memcpy(value, v, len), value[len] = 0;
        if (i == 0) enabled = !strcmp(value, "1");
        else if (i == 1) running = !strcmp(value, "1");
        else if (i == 2) volume = atoi(value);
        else if (i == 3) snprintf(pack_folder, sizeof pack_folder, "%s", value);
        else if (i == 4) npacks = atoi(value);
        else login_on = !strcmp(value, "1");
    }
    // The popup shows the pretty title of the selected folder, as the macOS popup does.
    size_t plen = strlen(pack_folder);
    if (plen >= sizeof pack_shown) plen = sizeof pack_shown - 1;
    memcpy(pack_shown, pack_folder, plen), pack_shown[plen] = 0;
    for (int i = 0; i < n_installed; i++)
        if (!strcmp(inst_folder[i], pack_folder)) {
            size_t len = strlen(inst_title[i]);
            if (len >= sizeof pack_shown) len = sizeof pack_shown - 1;
            memcpy(pack_shown, inst_title[i], len), pack_shown[len] = 0;
        }

    // Opening the app starts the engine when the sound is on; one attempt, whose real error
    // (helper missing, no keyboard, no pack) reaches the notice row through its output.
    if (enabled && !running && !tried_start) {
        tried_start = true;
        char *start[] = {"klacko", "start", NULL};
        run_argv(start, on_start_report, NULL);
    }
    gtk_widget_queue_draw(area);
}

static void refresh(void) {
    char *status[] = {"klacko", "status", "-m", NULL};
    run_argv(status, on_status, NULL);
    char *packs[] = {"klacko", "packs", NULL};
    run_argv(packs, on_installed_list, NULL);
}

static void on_action(int rc, const char *out, gpointer data) {
    (void)data, (void)rc;
    char line[200] = "";
    first_line(out, line, sizeof line);
    if (line[0] && strncmp(line, "klacko:", 7)) say(line); // real messages, not banners
    refresh();
}

static void run_quiet(char *const argv[]) { run_argv(argv, on_action, NULL); }

static void on_download_done(int rc, const char *out, gpointer data) {
    (void)data;
    downloading = false;
    char line[200] = "";
    first_line(out, line, sizeof line);
    if (rc == 0 && line[0]) say(line);
    else if (rc != 0) say(line[0] ? line : "download failed");
    refresh();
}

static void download_chosen(GtkMenuItem *item, gpointer data) {
    (void)item;
    int index = GPOINTER_TO_INT(data);
    if (index < 0 || index >= n_online) return;
    downloading = true;
    char what[160];
    snprintf(what, sizeof what, "downloading %s...", online_title[index]);
    say(what);
    gtk_widget_queue_draw(area);
    char *argv[] = {"klacko", "download", online_folder[index], NULL};
    run_argv(argv, on_download_done, NULL);
}

static GdkEventButton *pending_menu_event; // kept so the menu can pop where the user clicked
static GtkWidget *dark_menu(void);

static void on_online_list(int rc, const char *out, gpointer data) {
    (void)data;
    if (rc != 0) return;
    n_online = 0;
    const char *p = out;
    while (p && *p && n_online < 32) {
        char folder[64] = "", title[64] = "";
        if (sscanf(p, "%63[^\t]\t%63[^\n]", folder, title) == 2) {
            snprintf(online_folder[n_online], sizeof online_folder[0], "%s", folder);
            snprintf(online_title[n_online], sizeof online_title[0], "%s", title);
            n_online++;
        }
        const char *eol = strchr(p, '\n');
        if (!eol) break;
        p = eol + 1;
    }
    // The menu only exists once the list is here: pop it where the user clicked.
    if (pending_menu_event && n_online) {
        GtkWidget *menu = dark_menu();
        for (int i = 0; i < n_online; i++) {
            GtkWidget *item = gtk_menu_item_new_with_label(online_title[i]);
            g_signal_connect(item, "activate", G_CALLBACK(download_chosen), GINT_TO_POINTER(i));
            gtk_menu_shell_append(GTK_MENU_SHELL(menu), item);
        }
        gtk_widget_show_all(menu);
        gtk_menu_popup_at_pointer(GTK_MENU(menu), (const GdkEvent *)pending_menu_event);
        gdk_event_free((GdkEvent *)pending_menu_event);
        pending_menu_event = NULL;
    }
}

// Dark, monospace menus so the desktop theme cannot restyle them.
static GtkWidget *dark_menu(void) {
    static bool styled;
    if (!styled) {
        styled = true;
        GtkCssProvider *css = gtk_css_provider_new();
        gtk_css_provider_load_from_data(css,
                                        "menu, menuitem { background: black; color: white; "
                                        "font-family: 'DejaVu Sans Mono'; font-size: 12px; }\n",
                                        -1, NULL);
        gtk_style_context_add_provider_for_screen(gdk_screen_get_default(), GTK_STYLE_PROVIDER(css),
                                                  GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
    return gtk_menu_new();
}

// The get-more popup: every online monkeytype pack, like the macOS morePopup. The list
// comes from the CLI async, so the menu pops when it arrives, at the click's position.
static void show_more_menu(GdkEventButton *at) {
    free(pending_menu_event);
    pending_menu_event = (GdkEventButton *)gdk_event_copy((const GdkEvent *)at);
    char *list[] = {"klacko", "download", "--list", NULL};
    run_argv(list, on_online_list, NULL);
}

static void pack_chosen(GtkMenuItem *item, gpointer data) {
    (void)item;
    run_quiet((char *[]){"klacko", "pack", (char *)data, NULL});
}

static void show_pack_menu(GdkEventButton *at) {
    GtkWidget *menu = dark_menu();
    for (int i = 0; i < n_installed; i++) {
        GtkWidget *item = gtk_menu_item_new_with_label(inst_title[i][0] ? inst_title[i] : inst_folder[i]);
        g_object_set_data_full(G_OBJECT(item), "folder", g_strdup(inst_folder[i]), g_free);
        g_signal_connect(item, "activate", G_CALLBACK(pack_chosen), g_object_get_data(G_OBJECT(item), "folder"));
        gtk_menu_shell_append(GTK_MENU_SHELL(menu), item);
    }
    if (!n_installed) {
        GtkWidget *item = gtk_menu_item_new_with_label("(no packs installed)");
        gtk_widget_set_sensitive(item, FALSE);
        gtk_menu_shell_append(GTK_MENU_SHELL(menu), item);
    }
    gtk_widget_show_all(menu);
    gtk_menu_popup_at_pointer(GTK_MENU(menu), (const GdkEvent *)at);
}

static void on_update_check(int rc, const char *out, gpointer data) {
    (void)data;
    updating = false;
    newest[0] = 0;
    if (rc == 0) {
        const char *v = strstr(out, "newest=");
        if (v) sscanf(v + 7, "%63[^\n]", newest);
        if (!newest[0]) say("up to date");
    } else {
        say("cannot check for updates");
    }
    gtk_widget_queue_draw(area);
}

static void on_update_done(int rc, const char *out, gpointer data) {
    (void)data;
    updating = false;
    char line[200] = "";
    first_line(out, line, sizeof line);
    say(rc == 0 && line[0] ? line : (line[0] ? line : "update failed or was cancelled"));
    newest[0] = 0;
    refresh();
}

static void check_updates(void) {
    updating = true;
    say("checking for updates...");
    gtk_widget_queue_draw(area);
    char *argv[] = {"klacko", "update", "--check", NULL};
    run_argv(argv, on_update_check, NULL);
}

static void apply_update(void) {
    updating = true;
    char what[96];
    snprintf(what, sizeof what, "downloading %s...", newest);
    say(what);
    gtk_widget_queue_draw(area);
    char *argv[] = {"klacko", "update", "--yes", NULL};
    run_argv(argv, on_update_done, NULL);
}

static void on_folder_found(int rc, const char *out, gpointer data) {
    (void)data;
    if (rc != 0 || !*out) return;
    char dir[PATH_MAX] = "";
    sscanf(out, "%s", dir);
    char *argv[] = {"xdg-open", dir, NULL};
    run_argv(argv, NULL, NULL);
}

static void open_folder(void) {
    char *argv[] = {"klacko", "folder", NULL};
    run_argv(argv, on_folder_found, NULL);
}

static void on_stop_quit(int rc, const char *out, gpointer data) {
    (void)rc, (void)out, (void)data;
    g_application_quit(G_APPLICATION(gtk_window_get_application(GTK_WINDOW(win))));
}

static void quit_klacko(void) {
    char *argv[] = {"klacko", "stop", NULL};
    run_argv(argv, on_stop_quit, NULL);
}

// ---- geometry ----------------------------------------------------------------------

typedef struct {
    cairo_t *cr;
} Measurer;

// Text width with the mono font; used by both drawing and hit tests so they never disagree.
static double measure(const char *what, double size, bool bold) {
    static cairo_surface_t *surface;
    static cairo_t *cr;
    if (!surface) {
        surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, 1, 1);
        cr = cairo_create(surface);
    }
    cairo_select_font_face(cr, MONO, CAIRO_FONT_SLANT_NORMAL,
                           bold ? CAIRO_FONT_WEIGHT_BOLD : CAIRO_FONT_WEIGHT_NORMAL);
    cairo_set_font_size(cr, size);
    cairo_text_extents_t ex;
    cairo_text_extents(cr, what, &ex);
    return ex.x_advance;
}

// The notice is its own row between the popups and the second separator, wrapped to the
// window width (never wider); each line shifts the rows below it down, like the macOS fit().
static int notice_lines(void) {
    if (!notice[0]) return 0;
    int n = 1;
    double col = 0;
    char word[256];
    const char *p = notice;
    while (*p) {
        int len = 0;
        while (*p == ' ') p++;
        while (p[len] && p[len] != ' ') len++;
        if (!len) break;
        memcpy(word, p, len), word[len] = 0;
        double w = measure(word, 12, false);
        double next = col ? col + measure(" ", 12, false) + w : w;
        if (next > WIN_W - 2 * PAD && col > 0) n++, col = w;
        else col = next;
        p += len;
    }
    return n;
}

static int notice_extra(void) { return notice_lines() ? 22 + (notice_lines() - 1) * 18 : 0; }

// Row centers (logical px, from the macOS window). The notice row sits between the popups
// and the second separator, pushing the rows below it down like the grown macOS window.
static double row_y(int row) {
    static const double base[7] = {130, 157, 186, 215, 251, 295, 325}; // status..version
    int shift = row >= 5 ? notice_extra() : 0;
    return base[row] + shift;
}

static double buttons_y(void) { return 360 + notice_extra(); }

static double sep2_y(void) { return 273 + notice_extra(); }

// A control button " title ": text width + symmetric 9 px padding, height 24 (Theme.button).
static double button_w(const char *title) {
    double w = measure(title, 12, false) + 18;
    return w < 28 ? 28 : w;
}

static void more_box(double *x, double *w) { // the "download a monkeytype pack" popup
    *x = PAD + 84 + 12;
    *w = measure("download a monkeytype pack", 12, false) + 30; // 9 + chevron + 9, symmetric
}

static void pack_box(double *x, double *w) { // the sound-pack popup
    *x = PAD + 84 + 12;
    *w = measure(pack_shown[0] ? pack_shown : "sound pack", 12, false) + 30;
}

static void update_button_rect(double *x, double *w, char *title, size_t cap) {
    if (updating) snprintf(title, cap, "downloading...");
    else if (newest[0]) snprintf(title, cap, "update to %s", newest);
    else snprintf(title, cap, "check for updates");
    *w = button_w(title);
    *x = WIN_W - PAD - *w;
}

static void slider_track(double *x0, double *x1, double *y) {
    *x0 = PAD + 84 + 12;
    *x1 = 340;
    *y = row_y(2);
}

// ---- drawing ----------------------------------------------------------------------

static void text_at(cairo_t *cr, double x, double y_center, const char *what, double size, bool bold, bool bright,
                    double right_edge) {
    cairo_select_font_face(cr, MONO, CAIRO_FONT_SLANT_NORMAL,
                           bold ? CAIRO_FONT_WEIGHT_BOLD : CAIRO_FONT_WEIGHT_NORMAL);
    cairo_set_font_size(cr, size);
    cairo_text_extents_t ex;
    cairo_text_extents(cr, what, &ex);
    cairo_set_source_rgb(cr, bright ? 1 : 0.55, bright ? 1 : 0.55, bright ? 1 : 0.55);
    cairo_move_to(cr, right_edge >= 0 ? right_edge - ex.x_advance : x, y_center - ex.y_bearing - ex.height / 2);
    cairo_show_text(cr, what);
}

static void frame_box(cairo_t *cr, double x, double y, double w, double h, bool invert) {
    cairo_set_line_width(cr, 1);
    cairo_rectangle(cr, x + 0.5, y + 0.5, w, h);
    if (invert) {
        cairo_set_source_rgb(cr, FG);
        cairo_fill_preserve(cr);
        cairo_set_source_rgb(cr, FG);
    } else {
        cairo_set_source_rgb(cr, EDGE);
    }
    cairo_stroke(cr);
}

// A 28x24 square control with a glyph, like the [i] / [x] buttons.
static void glyph_button(cairo_t *cr, double x, double y, const char *glyph, bool hovered) {
    frame_box(cr, x, y, 28, 24, hovered);
    cairo_select_font_face(cr, MONO, CAIRO_FONT_SLANT_NORMAL, CAIRO_FONT_WEIGHT_NORMAL);
    cairo_set_font_size(cr, 12);
    cairo_text_extents_t ex;
    cairo_text_extents(cr, glyph, &ex);
    cairo_move_to(cr, x + 14 - ex.x_advance / 2, y + 12 - ex.y_bearing - ex.height / 2);
    cairo_set_source_rgb(cr, hovered ? 0 : 1, hovered ? 0 : 1, hovered ? 0 : 1);
    cairo_show_text(cr, glyph);
}


// macOS checkbox (Theme.box): a 14x14 square outline, always unfilled; checked adds the cross.
static void draw_check(cairo_t *cr, double x, double y, bool checked) {
    cairo_set_line_width(cr, 1);
    cairo_rectangle(cr, x + 0.5, y + 0.5, 13, 13);
    cairo_set_source_rgb(cr, FG);
    cairo_stroke(cr);
    if (!checked) return;
    cairo_move_to(cr, x + 3.5, y + 3.5);
    cairo_line_to(cr, x + 10.5, y + 10.5);
    cairo_move_to(cr, x + 10.5, y + 3.5);
    cairo_line_to(cr, x + 3.5, y + 10.5);
    cairo_stroke(cr);
}

// macOS popup: outlined box, title, a single clean chevron drawn in cairo at the right.
static void draw_popup(cairo_t *cr, double x, double w, double y_center, const char *title, bool chevrons) {
    frame_box(cr, x, y_center - 12, w, 24, false);
    cairo_select_font_face(cr, MONO, CAIRO_FONT_SLANT_NORMAL, CAIRO_FONT_WEIGHT_NORMAL);
    cairo_set_font_size(cr, 12);
    cairo_text_extents_t ex;
    cairo_text_extents(cr, title, &ex);
    cairo_set_source_rgb(cr, FG);
    cairo_move_to(cr, x + 9, y_center - ex.y_bearing - ex.height / 2);
    cairo_show_text(cr, title);
    double ax = x + w - 12.5, ay = y_center; // chevron: 9 px of space to its right, like the left pad
    cairo_set_line_width(cr, 1.4);
    cairo_set_line_cap(cr, CAIRO_LINE_CAP_ROUND);
    cairo_set_line_join(cr, CAIRO_LINE_JOIN_ROUND);
    cairo_move_to(cr, ax - 3.5, ay - 2);
    cairo_line_to(cr, ax, ay + 2);
    cairo_line_to(cr, ax + 3.5, ay - 2);
    cairo_stroke(cr);
    (void)chevrons;
}

static void draw_button(cairo_t *cr, double anchor, double y_center, const char *title, bool right_align, bool active,
                        bool hovered) {
    char padded[128];
    snprintf(padded, sizeof padded, " %s ", title);
    double w = button_w(title);
    double x = right_align ? anchor - w : anchor;
    bool lit = active && hovered;
    frame_box(cr, x, y_center - 12, w, 24, lit);
    cairo_select_font_face(cr, MONO, CAIRO_FONT_SLANT_NORMAL, CAIRO_FONT_WEIGHT_NORMAL);
    cairo_set_font_size(cr, 12);
    cairo_text_extents_t ex;
    cairo_text_extents(cr, padded, &ex);
    cairo_move_to(cr, x + (w - ex.x_advance) / 2, y_center - ex.y_bearing - ex.height / 2);
    if (lit) cairo_set_source_rgb(cr, 0, 0, 0);
    else if (!active) cairo_set_source_rgb(cr, DIM);
    else cairo_set_source_rgb(cr, FG);
    cairo_show_text(cr, padded);
}

// The logo, drawn in cairo (not text): the macOS KeyboardLogo box art — 5 keys over a
// spacebar, one key down, the cursor blinking; the animation order is the macOS one.
// Geometry is geometric (cells), so no desktop font can change it: 16 cells wide,
// 5 cells tall, matching the reference's 125x63.
static void draw_logo(cairo_t *cr) {
    static const int order[] = {2, 0, 4, 1, 5, 3, 2, 1};
    int pressed = order[logo_tick % 8];
    bool cursor = logo_tick % 2 == 0;
    const double x0 = 27, y0 = 20.3, cw = 7.9, rh = 16.4; // strokes land where the reference's do
    double bx(int i) { return x0 + (i + 0.5) * cw; } // stroke centers, like border glyphs
    double by(int j) { return y0 + (j + 0.5) * rh; }
    cairo_set_source_rgb(cr, FG);
    cairo_set_line_width(cr, 1);
    // horizontal lines: top full, below the keys full, bottom full — no divider across row 3
    cairo_move_to(cr, bx(0), by(0) + 0.5);
    cairo_line_to(cr, bx(15), by(0) + 0.5);
    cairo_move_to(cr, bx(0), by(2) + 0.5);
    cairo_line_to(cr, bx(15), by(2) + 0.5);
    cairo_move_to(cr, bx(0), by(4) + 0.5);
    cairo_line_to(cr, bx(15), by(4) + 0.5);
    // verticals per the grid: edges and cell boundaries 3,6,9,12 above the spacebar; the
    // col-3 divider continues to the bottom (│██│ ... └──┴), the others stop at the mid line
    for (int k = 0; k <= 15; k += 3) {
        double stop = k == 3 ? by(4) : k == 0 || k == 15 ? by(4) : by(2);
        cairo_move_to(cr, bx(k) + 0.5, by(0));
        cairo_line_to(cr, bx(k) + 0.5, stop);
    }
    cairo_stroke(cr);
    // the pressed key: white block inside its cell (keys 0-4 on the top row, 5 is the left key)
    if (pressed < 5) {
        double l = bx(pressed * 3) + 0.5 * cw, r = bx(pressed * 3 + 3) - 0.5 * cw;
        cairo_rectangle(cr, l, by(1) - rh / 2 + 1.5, r - l, rh - 3);
    } else {
        double l = bx(0) + 0.5 * cw, r = bx(3) - 0.5 * cw;
        cairo_rectangle(cr, l, by(3) - rh / 2 + 1.5, r - l, rh - 3);
    }
    cairo_fill(cr);
    if (cursor) cairo_rectangle(cr, x0 + 9 * cw + 1, by(3) - rh / 2 + 2, cw * 0.45, rh - 4), cairo_fill(cr);
}

static gboolean on_draw(GtkWidget *widget, cairo_t *cr, gpointer data) {
    (void)widget, (void)data;
    cairo_set_source_rgb(cr, 0, 0, 0);
    cairo_paint(cr);

    draw_logo(cr);
    text_at(cr, 173, 47, "Klacko", 20, true, true, -1);
    text_at(cr, 173, 83, "typing sound · monkeytype style", 11, false, false, -1);
    glyph_button(cr, WIN_W - 14 - 28, 14, "x", hover_close);
    glyph_button(cr, WIN_W - 14 - 28 - 8 - 28, 14, "i", hover_info);

    cairo_set_line_width(cr, 1);
    cairo_set_source_rgb(cr, LINE);
    cairo_move_to(cr, PAD, 107.5);
    cairo_line_to(cr, WIN_W - PAD, 107.5);
    cairo_stroke(cr);

    // [x] running / [ ] off / [!] no sound pack
    const char *mark = !enabled ? "[ ]" : !npacks ? "[!]" : !running ? "[.]" : "[x]";
    const char *what = !enabled   ? "off"
                       : !npacks  ? "no sound pack - download one below"
                       : !running ? "starting..."
                                  : "running";
    text_at(cr, PAD, row_y(0), mark, 13, true, true, -1);
    text_at(cr, PAD + measure(mark, 13, true) + 8, row_y(0), what, 12, false, false, -1);

    draw_check(cr, PAD, row_y(1) - 7, enabled);
    text_at(cr, PAD + 22, row_y(1), "play sound when i type", 12, false, true, -1);

    // volume: right-aligned dim label, the square-knob track, the % at the right edge
    double x0, x1, vy;
    slider_track(&x0, &x1, &vy);
    text_at(cr, 0, vy, "volume", 12, false, false, PAD + 84);
    cairo_set_line_width(cr, 2);
    cairo_set_source_rgb(cr, LINE);
    cairo_move_to(cr, x0, vy + 0.5);
    cairo_line_to(cr, x1, vy + 0.5);
    cairo_stroke(cr);
    int shown = volume_drag >= 0 ? volume_drag : volume;
    cairo_set_source_rgb(cr, FG);
    cairo_move_to(cr, x0, vy + 1);
    cairo_line_to(cr, x0 + (x1 - x0) * shown / 100.0, vy + 1);
    cairo_set_line_width(cr, 2);
    cairo_stroke(cr);
    double knob = x0 + (x1 - x0) * shown / 100.0;
    cairo_rectangle(cr, knob - 6, vy - 6, 12, 12);
    cairo_fill(cr);
    char percent[8];
    snprintf(percent, sizeof percent, "%d%%", shown);
    text_at(cr, 0, vy, percent, 12, false, false, WIN_W - PAD);

    // sound pack popup
    text_at(cr, 0, row_y(3), "sound pack", 12, false, false, PAD + 84);
    double px, pw;
    pack_box(&px, &pw);
    draw_popup(cr, px, pw, row_y(3), pack_shown[0] ? pack_shown : "sound pack", true);

    // get more popup + spinner
    text_at(cr, 0, row_y(4), "get more", 12, false, false, PAD + 84);
    double mx, mw;
    more_box(&mx, &mw);
    draw_popup(cr, mx, mw, row_y(4), "download a monkeytype pack", true);
    if (downloading || updating) { // a small arc spinner, turning while busy
        double sx = mx + mw + 14, sy = row_y(4);
        cairo_set_source_rgb(cr, FG);
        cairo_set_line_width(cr, 2);
        cairo_arc(cr, sx, sy, 6, spin * 0.7, spin * 0.7 + 4.2);
        cairo_stroke(cr);
    }
    if (notice[0]) { // the notice wrapped to the window width; it can never widen it
        char word[256], line[300] = "";
        double col = 0, top = sep2_y() - notice_extra() + 11;
        const char *p = notice;
        while (*p) {
            int len = 0;
            while (*p == ' ') p++;
            while (p[len] && p[len] != ' ') len++;
            if (!len) break;
            memcpy(word, p, len), word[len] = 0;
            double w = measure(word, 12, false);
            if (col && col + measure(" ", 12, false) + w > WIN_W - 2 * PAD) {
                text_at(cr, PAD, top, line, 12, false, false, -1);
                top += 18, line[0] = 0, col = 0;
            }
            if (line[0]) strcat(line, " ");
            strcat(line, word);
            col += (col ? measure(" ", 12, false) : 0) + w;
            p += len;
        }
        text_at(cr, PAD, top, line, 12, false, false, -1);
    }

    cairo_set_source_rgb(cr, LINE);
    cairo_move_to(cr, PAD, sep2_y() + 0.5);
    cairo_line_to(cr, WIN_W - PAD, sep2_y() + 0.5);
    cairo_stroke(cr);

    draw_check(cr, PAD, row_y(5) - 7, login_on);
    text_at(cr, PAD + 22, row_y(5), "start Klacko at login", 12, false, true, -1);

    char ver[64];
    snprintf(ver, sizeof ver, "version %s", VERSION);
    text_at(cr, PAD, row_y(6), ver, 12, false, false, -1);
    char utitle[128];
    double ux, uw;
    update_button_rect(&ux, &uw, utitle, sizeof utitle);
    draw_button(cr, WIN_W - PAD, row_y(6), utitle, true, !updating, false);

    draw_button(cr, PAD, buttons_y(), "show sounds folder", false, true, false);
    draw_button(cr, WIN_W - PAD, buttons_y(), "quit Klacko", true, true, false);
    return FALSE;
}

static gboolean logo_pulse(gpointer data) {
    (void)data;
    logo_tick++;
    if (downloading || updating) spin++; // the busy spinner turns between frames
    gtk_widget_queue_draw(area);
    return G_SOURCE_CONTINUE;
}

// ---- input ------------------------------------------------------------------------

static bool in_rect(double px, double py, double x, double y, double w, double h) {
    return px >= x && px <= x + w && py >= y && py <= y + h;
}

static gboolean on_button(GtkWidget *widget, GdkEventButton *ev, gpointer data) {
    (void)widget, (void)data;
    if (ev->type == GDK_BUTTON_RELEASE) {
        if (volume_drag >= 0) {
            char text[16];
            snprintf(text, sizeof text, "%d", volume_drag);
            run_quiet((char *[]){"klacko", "volume", text, NULL});
            volume_drag = -1;
            gtk_widget_queue_draw(area);
        }
        return TRUE;
    }
    if (ev->button != 1) return FALSE;

    // [x] closes (the sound keeps running), [i] opens the About panel — like macOS.
    if (in_rect(ev->x, ev->y, WIN_W - 14 - 28, 14, 28, 24)) {
        gtk_widget_hide(win);
        return TRUE;
    }
    if (in_rect(ev->x, ev->y, WIN_W - 14 - 28 - 8 - 28, 14, 28, 24)) {
        if (!about) {
            about = gtk_window_new(GTK_WINDOW_TOPLEVEL);
            gtk_window_set_title(GTK_WINDOW(about), "About Klacko");
            gtk_window_set_keep_above(GTK_WINDOW(about), TRUE);
            gtk_window_set_resizable(GTK_WINDOW(about), FALSE);
            GtkWidget *label = gtk_label_new(NULL);
            char body[1024];
            snprintf(body, sizeof body,
                     "Klacko %s\nmade by leotawee\n\n"
                     "<span foreground='#8c8c8c'>sounds: monkeytype (GPL-3.0)\n"
                     "nk creams recorded by Glarses\n"
                     "not affiliated with monkeytype\n\n</span>"
                     "made for fun, with no harmful intent.\n"
                     "<span foreground='#8c8c8c'>your keys are never stored or sent.\n\n"
                     "want something removed?</span>\ncontact@meo.in.th",
                     VERSION);
            gtk_label_set_markup(GTK_LABEL(label), body);
            gtk_widget_set_name(label, "about");
            GtkCssProvider *p = gtk_css_provider_new();
            gtk_css_provider_load_from_data(p,
                                            "* { background: black; color: white; font-family: 'DejaVu Sans Mono';"
                                            " font-size: 12px; padding: 24px; }\n",
                                            -1, NULL);
            gtk_style_context_add_provider(gtk_widget_get_style_context(label), GTK_STYLE_PROVIDER(p),
                                           GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
            gtk_container_add(GTK_CONTAINER(about), label);
            g_signal_connect(about, "delete-event", G_CALLBACK(gtk_widget_hide_on_delete), NULL);
            gtk_widget_show_all(about);
        }
        gtk_window_present(GTK_WINDOW(about));
        return TRUE;
    }

    int row = -1;
    for (int i = 0; i < 7; i++)
        if (ev->y > row_y(i) - 16 && ev->y < row_y(i) + 16) row = i;
    double by = buttons_y();

    if (row == 1) { // play sound when i type
        run_quiet((char *[]){"klacko", enabled ? "off" : "on", NULL});
        return TRUE;
    }
    if (row == 2) { // volume: press starts a drag, release applies
        double x0, x1, vy;
        slider_track(&x0, &x1, &vy);
        if (ev->x >= x0 - 8 && ev->x <= x1 + 8) {
            double t = (ev->x - x0) / (x1 - x0);
            volume_drag = t < 0 ? 0 : t > 1 ? 100 : (int)(t * 100 + 0.5);
            gtk_widget_queue_draw(area);
        }
        return TRUE;
    }
    {
        double px, pw;
        pack_box(&px, &pw);
        if (in_rect(ev->x, ev->y, px, row_y(3) - 12, pw, 24)) {
            show_pack_menu(ev);
            return TRUE;
        }
    }
    {
        double mx, mw;
        more_box(&mx, &mw);
        if (in_rect(ev->x, ev->y, mx, row_y(4) - 12, mw, 24)) {
            if (!downloading) show_more_menu(ev);
            return TRUE;
        }
    }
    if (row == 5) { // start Klacko at login
        run_quiet((char *[]){"klacko", "login", login_on ? "off" : "on", NULL});
        return TRUE;
    }
    {
        char utitle[128];
        double ux, uw;
        update_button_rect(&ux, &uw, utitle, sizeof utitle);
        if (in_rect(ev->x, ev->y, ux, row_y(6) - 12, uw, 24)) {
            if (!updating) {
                if (newest[0]) apply_update();
                else check_updates();
            }
            return TRUE;
        }
    }
    if (in_rect(ev->x, ev->y, PAD, by - 12, button_w("show sounds folder"), 24)) {
        open_folder();
        return TRUE;
    }
    if (in_rect(ev->x, ev->y, WIN_W - PAD - button_w("quit Klacko"), by - 12, button_w("quit Klacko"), 24)) {
        quit_klacko();
        return TRUE;
    }
    // Anywhere else: drag the frameless window, like isMovableByWindowBackground.
    gtk_window_begin_move_drag(GTK_WINDOW(win), (gint)ev->button, (gint)ev->x_root, (gint)ev->y_root, ev->time);
    return TRUE;
}

static gboolean on_motion(GtkWidget *widget, GdkEventMotion *ev, gpointer data) {
    (void)widget, (void)data;
    hover_info = in_rect(ev->x, ev->y, WIN_W - 14 - 28 - 8 - 28, 14, 28, 24);
    hover_close = in_rect(ev->x, ev->y, WIN_W - 14 - 28, 14, 28, 24);
    if (volume_drag >= 0) {
        double x0, x1, vy;
        slider_track(&x0, &x1, &vy);
        double t = (ev->x - x0) / (x1 - x0);
        volume_drag = t < 0 ? 0 : t > 1 ? 100 : (int)(t * 100 + 0.5);
    }
    gtk_widget_queue_draw(area);
    return FALSE;
}

static gboolean on_focus(GtkWidget *widget, GdkEventFocus *ev, gpointer data) {
    (void)widget, (void)data, (void)ev;
    refresh();
    return FALSE;
}

static gboolean on_key(GtkWidget *widget, GdkEventKey *ev, gpointer data) {
    (void)widget, (void)data;
    if (ev->keyval == GDK_KEY_Escape) {
        gtk_widget_hide(win); // closing leaves the sound running
        return TRUE;
    }
    return FALSE;
}

// ---- app --------------------------------------------------------------------------

static void activate(GtkApplication *app, gpointer data) {
    (void)data;
    if (!win) {
        GtkCssProvider *css = gtk_css_provider_new();
        gtk_css_provider_load_from_data(css, "window, about { background-color: black; }\n", -1, NULL);
        gtk_style_context_add_provider_for_screen(gdk_screen_get_default(), GTK_STYLE_PROVIDER(css),
                                                  GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
        win = gtk_application_window_new(app);
        gtk_window_set_title(GTK_WINDOW(win), "Klacko");
        gtk_window_set_decorated(GTK_WINDOW(win), FALSE); // frameless, like the macOS Panel
        gtk_window_set_resizable(GTK_WINDOW(win), FALSE);
        gtk_window_set_default_size(GTK_WINDOW(win), WIN_W, 400);
        area = gtk_drawing_area_new();
        gtk_container_add(GTK_CONTAINER(win), area);
        gtk_widget_add_events(area, GDK_BUTTON_PRESS_MASK | GDK_BUTTON_RELEASE_MASK | GDK_POINTER_MOTION_MASK |
                                        GDK_BUTTON1_MOTION_MASK);
        g_signal_connect(area, "draw", G_CALLBACK(on_draw), NULL);
        g_signal_connect(area, "button-press-event", G_CALLBACK(on_button), NULL);
        g_signal_connect(area, "button-release-event", G_CALLBACK(on_button), NULL);
        g_signal_connect(area, "motion-notify-event", G_CALLBACK(on_motion), NULL);
        g_signal_connect(win, "focus-in-event", G_CALLBACK(on_focus), NULL);
        g_signal_connect(win, "key-press-event", G_CALLBACK(on_key), NULL);
        g_timeout_add(140, logo_pulse, NULL); // the macOS typing animation rate
        refresh();
        gtk_widget_show_all(win);
    }
    gtk_window_present(GTK_WINDOW(win)); // a second launch raises the running window
}

static void find_cli(void) {
    char self[PATH_MAX];
    ssize_t len = readlink("/proc/self/exe", self, sizeof self - 1);
    if (len > 0) {
        self[len] = 0;
        char *slash = strrchr(self, '/');
        if (slash) snprintf(cli, sizeof cli, "%.*s/klacko", (int)(slash - self), self);
    }
    if (!cli[0] || access(cli, X_OK)) snprintf(cli, sizeof cli, "klacko"); // fall back to $PATH
}

int main(int argc, char **argv) {
    (void)argc, (void)argv;
    find_cli();
    GtkApplication *app = gtk_application_new(GAPP, (GApplicationFlags)0);
    g_signal_connect(app, "activate", G_CALLBACK(activate), NULL);
    int rc = g_application_run(G_APPLICATION(app), 0, NULL);
    g_object_unref(app);
    return rc;
}
