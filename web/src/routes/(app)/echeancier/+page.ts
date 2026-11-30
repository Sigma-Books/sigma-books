// Échéancier d'un dossier (`?cabinet=<uuid>&dossier=<uuid>[&tiers=<uuid>|&ecriture=<uuid>]`) :
// conditions de règlement, assistant d'échéances et échéances (statut calculé par le serveur) d'un
// tiers ou d'une écriture validée. L'adresse `…&tiers=<uuid>` est celle qu'une fiche de tiers peut
// lier directement.
import {
	ECHEANCES_PAR_PAGE,
	lireEcheances,
	lireEcheancesTiers,
	listerConditions
} from '#lib/api/echeancier.ts';
import { listerTiers } from '#lib/api/referentiel.ts';
import { tenter } from '#lib/api/resultat.ts';
import { lireUuid } from '#lib/api/types.ts';
import { api } from '#lib/application.ts';
import { chargerDossier } from '#lib/contexte-dossier.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = ({ url }) => {
	const tiers = lireUuid(url.searchParams.get('tiers'));
	const ecriture = lireUuid(url.searchParams.get('ecriture'));
	return chargerDossier(url, async ({ cabinet, dossier }) => {
		const [conditions, tousTiers] = await Promise.all([
			listerConditions(api, cabinet, dossier),
			listerTiers(api, cabinet, dossier)
		]);
		// Une erreur de lecture (tiers ou écriture absents) s'affiche sous les sélecteurs.
		const cible =
			ecriture !== null
				? ({ nature: 'ecriture', id: ecriture } as const)
				: tiers !== null
					? ({ nature: 'tiers', id: tiers } as const)
					: null;
		const lecture =
			cible === null
				? null
				: await tenter(async () =>
						cible.nature === 'ecriture'
							? ({
									nature: 'ecriture',
									ecriture: await lireEcheances(api, cabinet, dossier, cible.id)
								} as const)
							: ({
									nature: 'tiers',
									// Échéances ouvertes d'un tiers, une route (filtre et pages du serveur).
									echeances: await lireEcheancesTiers(api, cabinet, dossier, cible.id, {
										limite: ECHEANCES_PAR_PAGE,
										ouvertes: true
									})
								} as const)
					);
		return { conditions, tiers: tousTiers, cible, lecture };
	});
};
