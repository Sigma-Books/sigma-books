// Contexte commun des écrans d'un dossier : cabinet et dossier lus dans l'URL (validés par
// `lireUuid`), cabinet activé (rotation de session), rôle du membre, nom du dossier et contexte
// régional du dossier (pays, devise, échelle décimale, fuseau, langue : `regional.ts`).

import { activerCabinet, api, membreDuCabinet } from './application.ts';
import { lireDossier } from './api/ressources.ts';
import { tenter, type Resultat } from './api/resultat.ts';
import { lireUuid, type CabinetMembre, type Dossier, type Uuid } from './api/types.ts';
import { fixerLangue, nouvelleNavigation } from './i18n/index.ts';
import { regionalDuDossier, type Regional } from './regional.ts';

export interface ContexteDossier {
	cabinet: Uuid;
	dossier: Uuid;
	membre: CabinetMembre;
	nomDossier: Dossier;
	/** Pays, devise de tenue, échelle, fuseau et langue du dossier, tels que l'API les renvoie. */
	regional: Regional;
}

/** Rôle auquel l'interface propose la modification du contexte du dossier (le serveur décide). */
export const ROLES_CONTEXTE: readonly string[] = ['administrateur'];
/** Rôle auquel l'interface propose de créer une version de paramètres fiscaux (le serveur décide). */
export const ROLES_PARAMETRES_CREATION: readonly string[] = ['administrateur'];
/** Rôles auxquels l'interface propose la saisie (simple masquage : le serveur décide, §20). */
export const ROLES_SAISIE: readonly string[] = ['administrateur', 'valideur', 'collaborateur'];
/** Rôles auxquels l'interface propose la création d'un tiers (Cedar `CreerTiers` ; le serveur décide). */
export const ROLES_TIERS_CREATION: readonly string[] = ['administrateur', 'valideur'];
/** Rôles qui tiennent la fiche d'un tiers et lisent ses coordonnées bancaires (l'auditeur n'a ni l'un ni l'autre). */
export const ROLES_TIERS_FICHE: readonly string[] = ['administrateur', 'valideur', 'collaborateur'];
/** Rôle auquel elle propose fusion, rupture de fusion et anonymisation (administrateur seul). */
export const ROLES_TIERS_ADMINISTRATION: readonly string[] = ['administrateur'];
/**
 * Rôles auxquels elle propose le paramétrage de la trésorerie : comptes de trésorerie, comptes
 * désignés, profils d'import, règles de suggestion (Cedar `ParametrerTresorerie` et
 * `ParametrerReleves`) et le figement d'un état de rapprochement (`FigerRapprochement`). Le dépôt,
 * l'import, l'arrêté de caisse, le pointage et la proposition de brouillon suivent
 * {@link ROLES_SAISIE} ; la lecture est ouverte aux quatre rôles. Le serveur décide.
 */
export const ROLES_TRESORERIE_PARAMETRAGE: readonly string[] = ['administrateur', 'valideur'];
/** Rôles auxquels elle propose la validation par lot et la contre-passation. */
export const ROLES_VALIDATION_LOT: readonly string[] = ['administrateur', 'valideur'];

/** Fil d'Ariane de la coquille (`page.data.fil`). */
export function filDepuis(c: ContexteDossier) {
	return {
		cabinet: { id: c.cabinet, nom: c.membre.nom },
		dossier: { id: c.dossier, nom: c.nomDossier.nom }
	};
}

/**
 * Charge le contexte, puis `suite` avec lui. `contenu` vaut `null` si l'adresse est invalide
 * (cabinet ou dossier absent ou mal formé).
 */
export async function chargerDossier<T>(
	url: URL,
	suite: (contexte: ContexteDossier) => Promise<T>
): Promise<{
	contenu: Resultat<{ contexte: ContexteDossier; valeur: T }> | null;
	fil?: ReturnType<typeof filDepuis>;
}> {
	const jeton = nouvelleNavigation();
	const cabinet = lireUuid(url.searchParams.get('cabinet'));
	const dossier = lireUuid(url.searchParams.get('dossier'));
	if (cabinet === null || dossier === null) return { contenu: null };
	const contenu = await tenter(async () => {
		await activerCabinet(cabinet);
		const [membre, nomDossier] = await Promise.all([
			membreDuCabinet(cabinet),
			lireDossier(api, cabinet, dossier)
		]);
		// Seul point de raccordement du contexte régional : l'API de lecture du dossier, dont
		// `estDossier` a déjà exigé les cinq réglages (sinon `reponse_invalide`).
		const regional = regionalDuDossier(nomDossier);
		// Le chargement d'un autre dossier a pu commencer depuis : sa langue l'emporte alors.
		fixerLangue(regional.langue, jeton);
		const contexte = { cabinet, dossier, membre, nomDossier, regional };
		return { contexte, valeur: await suite(contexte) };
	});
	return contenu.ok ? { contenu, fil: filDepuis(contenu.valeur.contexte) } : { contenu };
}
