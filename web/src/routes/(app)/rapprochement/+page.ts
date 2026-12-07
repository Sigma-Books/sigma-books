// Rapprochement bancaire d'un dossier (`?cabinet=<uuid>&dossier=<uuid>[&compte=<uuid>]`) : pointage manuel et
// partiel, suggestions, rupture, état à une date, figement et états figés d'un compte de trésorerie. Le serveur
// décide ; l'interface met en forme et masque selon le rôle.
import {
	lireLignesComptables,
	lireSuggestions,
	listerEtatsFiges,
	listerPointages
} from '#lib/api/rapprochement.ts';
import { tenter } from '#lib/api/resultat.ts';
import { listerComptesTresorerie } from '#lib/api/tresorerie.ts';
import { lireUuid } from '#lib/api/types.ts';
import { api } from '#lib/application.ts';
import { chargerDossier } from '#lib/contexte-dossier.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = ({ url }) => {
	const choisi = lireUuid(url.searchParams.get('compte'));
	return chargerDossier(url, async ({ cabinet, dossier }) => {
		const comptes = await listerComptesTresorerie(api, cabinet, dossier);
		const compte = comptes.find((c) => c.id === choisi) ?? null;
		// Les lectures du compte s'affichent chacune avec leur erreur, sans masquer la liste des comptes.
		const detail =
			compte === null
				? null
				: await tenter(async () => {
						const [suggestions, comptables, pointages, etats] = await Promise.all([
							lireSuggestions(api, cabinet, dossier, compte.id),
							lireLignesComptables(api, cabinet, dossier, compte.id),
							listerPointages(api, cabinet, dossier, compte.id),
							listerEtatsFiges(api, cabinet, dossier, compte.id)
						]);
						return { suggestions, comptables, pointages, etats };
					});
		return { comptes, choisi, compte, detail };
	});
};
