/* Souris virtuelle pour les essais : lit « X Y » (position), « + » (appui) et « - » (relâchement).
 * Elle reste branchée tant que son entrée est ouverte : une souris qui disparaît ferait perdre le survol. */
#include <linux/input-event-codes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wayland-client.h>

#include "wlr-virtual-pointer-unstable-v1-client-protocol.h"

static struct zwlr_virtual_pointer_manager_v1 *manager;

static void global(void *data, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version)
{
	if (strcmp(interface, zwlr_virtual_pointer_manager_v1_interface.name) == 0)
		manager = wl_registry_bind(registry, name, &zwlr_virtual_pointer_manager_v1_interface, 1);
}

static void global_remove(void *data, struct wl_registry *registry, uint32_t name)
{
}

static const struct wl_registry_listener listener = {.global = global, .global_remove = global_remove};

int main(int argc, char **argv)
{
	if (argc != 3) {
		fprintf(stderr, "usage : souris LARGEUR HAUTEUR\n");
		return 2;
	}
	uint32_t width = strtoul(argv[1], NULL, 10), height = strtoul(argv[2], NULL, 10), time = 0;
	struct wl_display *display = wl_display_connect(NULL);
	if (!display)
		return 1;
	wl_registry_add_listener(wl_display_get_registry(display), &listener, NULL);
	wl_display_roundtrip(display);
	if (!manager)
		return 1;
	struct zwlr_virtual_pointer_v1 *pointer =
		zwlr_virtual_pointer_manager_v1_create_virtual_pointer(manager, NULL);
	wl_display_roundtrip(display);
	printf("prête\n");
	fflush(stdout);

	char line[64];
	while (fgets(line, sizeof line, stdin)) {
		unsigned x, y;
		time += 10;
		if (line[0] == '+' || line[0] == '-')
			zwlr_virtual_pointer_v1_button(pointer, time, BTN_LEFT,
						       line[0] == '+' ? WL_POINTER_BUTTON_STATE_PRESSED
								      : WL_POINTER_BUTTON_STATE_RELEASED);
		else if (sscanf(line, "%u %u", &x, &y) == 2)
			zwlr_virtual_pointer_v1_motion_absolute(pointer, time, x, y, width, height);
		else
			continue;
		zwlr_virtual_pointer_v1_frame(pointer);
		wl_display_roundtrip(display);
	}
	return 0;
}
