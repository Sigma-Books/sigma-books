// Fiche d'un tiers (`?cabinet=<uuid>&dossier=<uuid>&tiers=<uuid>`), ou création sans `tiers`.
// Le plan de comptes (comptes collectifs), le pack pays (types d'identifiants, lu pour
// l'administrateur seulement : le serveur ne le rend qu'à qui crée un dossier) et les coordonnées
// bancaires (refusées à l'auditeur) sont lus à part : leur absence n'empêche pas d'afficher la fiche.
import { listerComptes } from '#lib/api/referentiel.ts';
import { lirePackPays } from '#lib/api/ressources.ts';
import { tenter } from '#lib/api/resultat.ts';
import { lireComptesBancaires, lireFicheTiers } from '#lib/api/tiers.ts';
import { lireUuid } from '#lib/api/types.ts';
import { api } from '#lib/application.ts';
import { chargerDossier, ROLES_CONTEXTE, ROLES_TIERS_FICHE } from '#lib/contexte-dossier.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = async ({ url }) => {
	const demande = url.searchParams.get('tiers');
	const tiers = demande === null ? null : lireUuid(demande);
	// Un identifiant illisible dans l'adresse n'ouvre jamais la création : adresse invalide.
	if (demande !== null && tiers === null) return { contenu: null };
	return chargerDossier(url, async ({ cabinet, dossier, membre }) => {
		const [fiche, comptes, pack, bancaires] = await Promise.all([
			tiers === null ? null : lireFicheTiers(api, cabinet, dossier, tiers),
			tenter(() => listerComptes(api, cabinet, dossier)),
			ROLES_CONTEXTE.includes(membre.role) ? tenter(() => lirePackPays(api, cabinet)) : null,
			tiers !== null && ROLES_TIERS_FICHE.includes(membre.role)
				? tenter(() => lireComptesBancaires(api, cabinet, dossier, tiers))
				: null
		]);
		return { fiche, comptes, pack, bancaires };
	});
};
