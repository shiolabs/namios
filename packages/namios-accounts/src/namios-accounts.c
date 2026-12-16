/* namios-accounts: libgoa-backend's add/refresh dialog without GNOME Settings, for browser
 * sign-in providers. Run by namios/gui/pages/accounts.rs.
 *
 *   namios-accounts add <provider>     google, ms_graph
 *   namios-accounts refresh <account id>
 *
 * Last line: `added <id>`, `refreshed <id>`, `cancelled` or `failed <why>`; exit 0, 1 or 2.
 */

#define GOA_API_IS_SUBJECT_TO_CHANGE
#define GOA_BACKEND_API_IS_SUBJECT_TO_CHANGE
#include <goa/goa.h>
#include <goabackend/goabackend.h>
#include <adwaita.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static int status = 2;
static GApplication *app;
static char *verb;
static char *what;

static void
finish (int code, const char *said)
{
  status = code;
  printf ("%s\n", said);
  fflush (stdout);
  g_application_release (app);
}

static void
failed (GError *error)
{
  if (g_error_matches (error, GOA_ERROR, GOA_ERROR_DIALOG_DISMISSED) ||
      g_error_matches (error, G_IO_ERROR, G_IO_ERROR_CANCELLED))
    {
      finish (1, "cancelled");
      return;
    }
  g_autofree char *said = g_strdup_printf ("failed %s", error->message);
  g_strdelimit (said, "\n", ' ');
  finish (2, said);
}

/* Mail off for this account, synchronously so it lands before exit. */
static void
mail_off (GoaObject *object)
{
  GoaAccount *account = goa_object_peek_account (object);
  if (account == NULL || goa_object_peek_mail (object) == NULL || goa_account_get_mail_disabled (account))
    return;
  GDBusProxy *proxy = G_DBUS_PROXY (account);
  g_autoptr (GVariant) reply = g_dbus_connection_call_sync (g_dbus_proxy_get_connection (proxy),
                                                            g_dbus_proxy_get_name (proxy),
                                                            g_dbus_proxy_get_object_path (proxy),
                                                            "org.freedesktop.DBus.Properties",
                                                            "Set",
                                                            g_variant_new ("(ssv)",
                                                                           "org.gnome.OnlineAccounts.Account",
                                                                           "MailDisabled",
                                                                           g_variant_new_boolean (TRUE)),
                                                            NULL,
                                                            G_DBUS_CALL_FLAGS_NONE,
                                                            5000,
                                                            NULL,
                                                            NULL);
}

static void
added (GObject *source, GAsyncResult *result, gpointer user_data)
{
  g_autoptr (GError) error = NULL;
  g_autoptr (GoaObject) object = goa_provider_add_account_finish (GOA_PROVIDER (source), result, &error);
  if (object == NULL)
    {
      failed (error);
      return;
    }
  mail_off (object);
  g_autofree char *said = g_strdup_printf ("added %s", goa_account_get_id (goa_object_peek_account (object)));
  finish (0, said);
}

static void
refreshed (GObject *source, GAsyncResult *result, gpointer user_data)
{
  g_autoptr (GError) error = NULL;
  if (!goa_provider_refresh_account_finish (GOA_PROVIDER (source), result, &error))
    {
      failed (error);
      return;
    }
  g_autofree char *said = g_strdup_printf ("refreshed %s", what);
  finish (0, said);
}

static void
got_client (GObject *source, GAsyncResult *result, gpointer user_data)
{
  g_autoptr (GError) error = NULL;
  /* Not freed: the dialog holds it. */
  GoaClient *client = goa_client_new_finish (result, &error);
  if (client == NULL)
    {
      failed (error);
      return;
    }
  if (g_str_equal (verb, "add"))
    {
      g_autoptr (GoaProvider) provider = goa_provider_get_for_provider_type (what);
      if (provider == NULL)
        {
          finish (2, "failed no such provider");
          return;
        }
      goa_provider_add_account (provider, client, NULL, NULL, added, NULL);
      return;
    }
  g_autoptr (GoaObject) object = goa_client_lookup_by_id (client, what);
  if (object == NULL)
    {
      finish (2, "failed no such account");
      return;
    }
  g_autoptr (GoaProvider) provider = goa_provider_get_for_provider_type (goa_account_get_provider_type (goa_object_peek_account (object)));
  if (provider == NULL)
    {
      finish (2, "failed no such provider");
      return;
    }
  goa_provider_refresh_account (provider, client, object, NULL, NULL, refreshed, NULL);
}

static void
activate (GApplication *application, gpointer user_data)
{
  static gboolean once;
  if (once)
    return;
  once = TRUE;
  /* No window until the dialog's; released in finish(). */
  g_application_hold (application);
  goa_client_new (NULL, got_client, NULL);
}

int
main (int argc, char **argv)
{
  if (argc != 3 || !(g_str_equal (argv[1], "add") || g_str_equal (argv[1], "refresh")))
    {
      fprintf (stderr, "usage: namios-accounts add <provider> | refresh <account id>\n");
      return 2;
    }
  verb = argv[1];
  what = argv[2];
  /* nixpkgs' goa reads the relative path etc/goa.conf, so run from / to get /etc/goa.conf. */
  if (chdir ("/") != 0)
    perror ("chdir");
  g_set_prgname ("namios-accounts");
  g_set_application_name ("Internet Accounts");
  app = G_APPLICATION (adw_application_new ("dev.namios.Accounts", G_APPLICATION_NON_UNIQUE));
  g_signal_connect (app, "activate", G_CALLBACK (activate), NULL);
  char *args[] = { argv[0], NULL };
  g_application_run (app, 1, args);
  g_object_unref (app);
  return status;
}
