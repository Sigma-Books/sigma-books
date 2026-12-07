// Trésorerie d'un dossier (`?cabinet=<uuid>&dossier=<uuid>[&compte=<uuid>]`) : comptes de trésorerie
// (banque, caisse, portefeuille) avec solde et avertissements du serveur, virements internes (585),
// fiche d'un compte (modification, arrêté de caisse). Le serveur calcule tout et décide.
import { listerComptes } from '#lib/api/referentiel.ts';
import { tenter } from '#lib/api/resultat.ts';
import {
	lireVirementsInternes,
	listerArretes,
	listerComptesTresorerie
} from '#lib/api/tresorerie.ts';
import { lireUuid } from '#lib/api/types.ts';
import { api } from '#lib/application.ts';
import { chargerDossier } from '#lib/contexte-dossier.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = ({ url }) => {
	const choisi = lireUuid(url.searchParams.get('compte'));
	return chargerDossier(url, async ({ cabinet, dossier }) => {
		const [comptes, plan, virements] = await Promise.all([
			listerComptesTresorerie(api, cabinet, dossier),
			listerComptes(api, cabinet, dossier),
			// Une erreur de lecture des virements s'affiche dans sa section, sans masquer les comptes.
			tenter(() => lireVirementsInternes(api, cabinet, dossier))
		]);
		const fiche = comptes.find((c) => c.id === choisi) ?? null;
		const arretes =
			fiche !== null && fiche.type === 'caisse'
				? await tenter(() => listerArretes(api, cabinet, dossier, fiche.id))
				: null;
		return { comptes, plan, virements, choisi, fiche, arretes };
	});
};
