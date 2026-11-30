// Liste des tiers d'un dossier (`?cabinet=<uuid>&dossier=<uuid>`) : première page lue ici avec le
// filtre par défaut (tiers actifs), appliqué par le serveur ; les suivantes et les changements de
// filtre à la demande (curseur de l'API). Le plan de comptes, lu à part, donne les types de tiers
// proposés au filtre : son absence n'empêche pas d'afficher la liste.
import { listerComptes } from '#lib/api/referentiel.ts';
import { tenter } from '#lib/api/resultat.ts';
import { listerPageTiers, TAILLE_PAGE_TIERS } from '#lib/api/tiers.ts';
import { api } from '#lib/application.ts';
import { chargerDossier } from '#lib/contexte-dossier.ts';
import { FILTRE_PAR_DEFAUT, filtreServeur } from '#lib/tiers.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = ({ url }) =>
	chargerDossier(url, async ({ cabinet, dossier }) => {
		const [premiere, comptes] = await Promise.all([
			tenter(() =>
				listerPageTiers(
					api,
					cabinet,
					dossier,
					null,
					TAILLE_PAGE_TIERS,
					filtreServeur(FILTRE_PAR_DEFAUT)
				)
			),
			tenter(() => listerComptes(api, cabinet, dossier))
		]);
		return { premiere, comptes };
	});
