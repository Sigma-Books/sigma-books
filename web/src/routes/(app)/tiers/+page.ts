// Liste des tiers d'un dossier (`?cabinet=<uuid>&dossier=<uuid>`) : première page lue ici, les
// suivantes à la demande (curseur de l'API).
import { tenter } from '#lib/api/resultat.ts';
import { listerPageTiers } from '#lib/api/tiers.ts';
import { api } from '#lib/application.ts';
import { chargerDossier } from '#lib/contexte-dossier.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = ({ url }) =>
	chargerDossier(url, ({ cabinet, dossier }) =>
		tenter(() => listerPageTiers(api, cabinet, dossier))
	);
