// Lettrage manuel d'un dossier (`?cabinet=<uuid>&dossier=<uuid>[&tiers=<uuid>|&compte=<uuid>]`) :
// lignes ouvertes (filtre du serveur) d'un tiers ou d'un compte lettrable, lettres et dé-lettrage. L'adresse
// `…&tiers=<uuid>` est celle qu'une fiche de tiers peut lier directement.
import { lireLettrageCompte, lireLettrageTiers } from '#lib/api/lettrage.ts';
import { listerComptes, listerTiers } from '#lib/api/referentiel.ts';
import { tenter } from '#lib/api/resultat.ts';
import { lireUuid } from '#lib/api/types.ts';
import { api } from '#lib/application.ts';
import { chargerDossier } from '#lib/contexte-dossier.ts';
import { LIGNES_PAR_PAGE } from '#lib/lettrage.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = ({ url }) => {
	const tiers = lireUuid(url.searchParams.get('tiers'));
	const compte = lireUuid(url.searchParams.get('compte'));
	return chargerDossier(url, async ({ cabinet, dossier }) => {
		const [tousTiers, comptes] = await Promise.all([
			listerTiers(api, cabinet, dossier),
			listerComptes(api, cabinet, dossier)
		]);
		// Lignes ouvertes seulement (filtre du serveur), comme l'écran à son ouverture.
		const page = { limite: LIGNES_PAR_PAGE, ouvertes: true };
		// Une erreur de lecture (compte non lettrable, tiers absent) s'affiche sous les sélecteurs.
		const cible =
			tiers !== null
				? ({ nature: 'tiers', id: tiers } as const)
				: compte !== null
					? ({ nature: 'compte', id: compte } as const)
					: null;
		const lecture =
			cible === null
				? null
				: await tenter(() =>
						cible.nature === 'tiers'
							? lireLettrageTiers(api, cabinet, dossier, cible.id, page)
							: lireLettrageCompte(api, cabinet, dossier, cible.id, page)
					);
		return { tiers: tousTiers, comptes, cible, lecture };
	});
};
