// Prélèvement et taxe sur les transferts d'argent : paramétrage des règles, comptes désignés,
// reconnaissance des lignes d'un import, proposition de brouillon et contrôle du calcul. Types, gardes et
// appels des routes `…/dossiers/{dossier}/prelevements/…`
// (`crates/api/src/serveur/routes/prelevements/`, ADR 0034 point 10 et précisions de la PR 14).
//
// Un mécanisme, pas une thèse comptable : le dossier choisit les comptes et les rôles ; le serveur lit
// chaque montant sur le RELEVÉ (rien n'est recalculé) et ne fait du calcul qu'un CONTRÔLE, dont l'écart
// n'empêche rien. Taux, plafond, assiette et exonérations viennent de la version des paramètres fiscaux
// du pays du dossier (ADR 0030) : l'interface n'en connaît aucun.

import type { ClientApi } from './client.ts';
import {
	curseurOuNul,
	entier,
	estCode,
	estDate,
	estId,
	estInstant,
	estNumero,
	estObjet,
	estSigne,
	estSigneNul,
	estTexteNul,
	identifiant,
	racine,
	requete
} from './commun-tresorerie.ts';
import { tableauDe } from './gardes.ts';
import type { Garde, Uuid } from './types.ts';

const base = (cabinet: Uuid, dossier: Uuid) => `${racine(cabinet, dossier)}/prelevements`;
const estPositif = (v: unknown): v is number => entier(v) && v >= 0;
/**
 * Code d'un prélèvement ou d'une exonération rendu par le serveur : un texte borné, sans autre garde. Sa forme
 * (codes génériques du socle fiscal) n'est pas devinée ici : le serveur contrôle les codes et tranche.
 */
export const estCodePrelevement = (v: unknown): v is string =>
	typeof v === 'string' && v.length >= 1 && v.length <= 200;

export type RolePrelevement = 'charge_prelevement' | 'dette_collectee';
export const ROLES_PRELEVEMENT: readonly RolePrelevement[] = [
	'charge_prelevement',
	'dette_collectee'
];
const estRole = (v: unknown): v is RolePrelevement =>
	typeof v === 'string' && (ROLES_PRELEVEMENT as readonly string[]).includes(v);

// --- Paramétrage et comptes désignés ----------------------------------------------------------

export interface PrelevementRegle {
	code: string;
	role: RolePrelevement;
	exoneration?: string | null;
}

export interface Parametrage {
	prelevements: PrelevementRegle[];
	compte_frais?: string | null;
}

export interface ParametrageRegle {
	/** Identifiant de la règle de suggestion de relevé qui porte le paramétrage. */
	id: Uuid;
	version: number;
	actif: boolean;
	parametrage: Parametrage;
	empreinte: string;
	cree_par: Uuid;
	cree_le: string;
}

export interface PageParametrages {
	parametrages: ParametrageRegle[];
	suivant: string | null;
}

const estParametrage = (v: unknown): v is Parametrage =>
	estObjet(v) &&
	tableauDe(
		v.prelevements,
		(p): p is PrelevementRegle =>
			estObjet(p) &&
			estCodePrelevement(p.code) &&
			estRole(p.role) &&
			(p.exoneration == null || estCodePrelevement(p.exoneration))
	) &&
	(v.compte_frais == null || estNumero(v.compte_frais));

export const estPageParametrages: Garde<PageParametrages> = (v): v is PageParametrages =>
	estObjet(v) &&
	tableauDe(
		v.parametrages,
		(p): p is ParametrageRegle =>
			estObjet(p) &&
			estId(p.id) &&
			estPositif(p.version) &&
			typeof p.actif === 'boolean' &&
			estParametrage(p.parametrage) &&
			typeof p.empreinte === 'string' &&
			estId(p.cree_par) &&
			estInstant(p.cree_le)
	) &&
	curseurOuNul(v.suivant);

export interface RoleDesigne {
	role: string;
	designe: { version: number; compte: string; cree_par: Uuid; cree_le: string } | null;
	/** Suggestions des données du plan : aucune tant que le fiscaliste n'a pas tranché. */
	suggestions: string[];
	a_confirmer_par: string;
}

export const estComptesPrelevement: Garde<{ roles: RoleDesigne[] }> = (
	v
): v is { roles: RoleDesigne[] } =>
	estObjet(v) &&
	tableauDe(
		v.roles,
		(r): r is RoleDesigne =>
			estObjet(r) &&
			estCode(r.role) &&
			(r.designe === null ||
				(estObjet(r.designe) &&
					estPositif(r.designe.version) &&
					estNumero(r.designe.compte) &&
					estId(r.designe.cree_par) &&
					estInstant(r.designe.cree_le))) &&
			tableauDe(r.suggestions, estNumero) &&
			estCode(r.a_confirmer_par)
	);

export function listerParametrages(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	apres?: string
): Promise<PageParametrages> {
	return api.lire(
		`${base(cabinet, dossier)}/regles${requete([
			['limite', 100],
			['apres', apres === undefined ? undefined : identifiant(apres)]
		])}`,
		estPageParametrages
	);
}

export interface CorpsParametrage {
	actif: boolean;
	prelevements: PrelevementRegle[];
	compte_frais?: string | null;
}

/** Version suivante du paramétrage d'une règle de suggestion (ajout seul ; désactiver : `actif: false`). */
export function publierParametrage(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	regle: string,
	corps: CorpsParametrage
): Promise<ParametrageRegle> {
	return api.muter(
		'POST',
		`${base(cabinet, dossier)}/regles/${identifiant(regle)}`,
		(v): v is ParametrageRegle => estPageParametrages({ parametrages: [v], suivant: null }),
		corps
	);
}

export function lireComptesPrelevement(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid
): Promise<{ roles: RoleDesigne[] }> {
	return api.lire(`${base(cabinet, dossier)}/comptes`, estComptesPrelevement);
}

/** Désigne le compte d'un rôle (version suivante, ajout seul). Aucun compte par défaut n'existe. */
export function designerComptePrelevement(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	role: RolePrelevement,
	compte: string
): Promise<{ roles: RoleDesigne[] }> {
	return api.muter('POST', `${base(cabinet, dossier)}/comptes`, estComptesPrelevement, {
		role,
		compte: compte.trim()
	});
}

// --- Contrôle, reconnaissance, propositions ---------------------------------------------------

export interface Exoneration {
	code: string;
	retenue: boolean;
	motif: string | null;
	fenetre_non_controlee: boolean;
}

/**
 * Contrôle du calcul d'un prélèvement : montant attendu (avant et après arrondi) à la date de l'opération,
 * montant LU sur le relevé et écart. Le montant du relevé n'est jamais recalculé ; un écart n'empêche rien.
 */
export interface Controle {
	code: string;
	version_parametres: string | null;
	/** `calcule`, `conforme`, `ecart`, `exonere` ou `non_calculable` (valeurs du serveur). */
	statut: string;
	motif: string | null;
	taux: string | null;
	plafond: string | null;
	a_valider: boolean;
	assiette: string;
	exoneration: Exoneration | null;
	attendu_avant_arrondi: string | null;
	attendu: string | null;
	lu: string | null;
	ecart: string | null;
}

const estControle = (v: unknown): v is Controle =>
	estObjet(v) &&
	typeof v.code === 'string' &&
	estTexteNul(v.version_parametres) &&
	estCode(v.statut) &&
	(v.motif === null || estCode(v.motif)) &&
	(v.taux === null || estSigne(v.taux)) &&
	(v.plafond === null || estSigne(v.plafond)) &&
	typeof v.a_valider === 'boolean' &&
	estSigne(v.assiette) &&
	(v.exoneration === null ||
		(estObjet(v.exoneration) &&
			typeof v.exoneration.code === 'string' &&
			typeof v.exoneration.retenue === 'boolean' &&
			(v.exoneration.motif === null || estCode(v.exoneration.motif)) &&
			typeof v.exoneration.fenetre_non_controlee === 'boolean')) &&
	estSigneNul(v.attendu_avant_arrondi) &&
	estSigneNul(v.attendu) &&
	estSigneNul(v.lu) &&
	estSigneNul(v.ecart);

export interface LigneReconnue {
	ligne_releve: Uuid;
	/** Rang physique de la ligne dans le fichier. */
	ligne: number;
	date: string;
	montant: string;
	/** Statut de la ligne (`a_proposer`, `proposee`, `comptabilisee`, `a_justifier`). */
	statut: string;
	reconnue: boolean;
	regle: Uuid | null;
	regle_version: number | null;
	parametrage_version: number | null;
	controles: Controle[];
}

export interface PageReconnaissance {
	import: Uuid;
	lignes: LigneReconnue[];
	suivant: number | null;
}

export const estPageReconnaissance: Garde<PageReconnaissance> = (v): v is PageReconnaissance =>
	estObjet(v) &&
	estId(v.import) &&
	tableauDe(
		v.lignes,
		(l): l is LigneReconnue =>
			estObjet(l) &&
			estId(l.ligne_releve) &&
			estPositif(l.ligne) &&
			estDate(l.date) &&
			estSigne(l.montant) &&
			estCode(l.statut) &&
			typeof l.reconnue === 'boolean' &&
			(l.regle == null || estId(l.regle)) &&
			(l.regle_version == null || estPositif(l.regle_version)) &&
			(l.parametrage_version == null || estPositif(l.parametrage_version)) &&
			tableauDe(l.controles, estControle)
	) &&
	(v.suivant === null || estPositif(v.suivant));

export const RECONNAISSANCE_PAR_PAGE = 100;

export function lireReconnaissance(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	importId: string,
	apres?: number
): Promise<PageReconnaissance> {
	if (apres !== undefined && !estPositif(apres)) throw new TypeError('curseur');
	return api.lire(
		`${base(cabinet, dossier)}/imports/${identifiant(importId)}/reconnaissance${requete([
			['limite', RECONNAISSANCE_PAR_PAGE],
			['apres', apres === undefined || apres === 0 ? undefined : apres]
		])}`,
		estPageReconnaissance
	);
}

/** Une opération : la ligne de paiement et les lignes du MÊME relevé que l'utilisateur lui rattache. */
export interface CorpsOperation {
	paiement: string;
	prelevements?: { code: string; ligne: string }[];
	frais?: string[];
}

export interface LigneOperation {
	ligne_releve: Uuid;
	ligne: number;
	/** `paiement`, `prelevement`, `frais` (valeurs du serveur, affichées telles quelles). */
	nature: string;
	code: string | null;
	montant: string;
}

export interface PropositionPrelevement {
	id: Uuid;
	brouillon: Uuid;
	paiement: Uuid;
	regle: Uuid;
	regle_version: number;
	parametrage_version: number;
	version_parametres: string | null;
	lignes: LigneOperation[];
	controles: Controle[];
}

export interface PropositionsPrelevement {
	propositions: PropositionPrelevement[];
	ignorees: { paiement: Uuid; ligne: number; code: string }[];
	avertissements: { ligne_releve: Uuid; brouillon: Uuid; champ: string; code: string }[];
}

const estLigneOperation = (l: unknown): l is LigneOperation =>
	estObjet(l) &&
	estId(l.ligne_releve) &&
	estPositif(l.ligne) &&
	estCode(l.nature) &&
	(l.code === null || typeof l.code === 'string') &&
	estSigne(l.montant);

export const estPropositionsPrelevement: Garde<PropositionsPrelevement> = (
	v
): v is PropositionsPrelevement =>
	estObjet(v) &&
	tableauDe(
		v.propositions,
		(p): p is PropositionPrelevement =>
			estObjet(p) &&
			estId(p.id) &&
			estId(p.brouillon) &&
			estId(p.paiement) &&
			estId(p.regle) &&
			estPositif(p.regle_version) &&
			estPositif(p.parametrage_version) &&
			estTexteNul(p.version_parametres) &&
			tableauDe(p.lignes, estLigneOperation) &&
			tableauDe(p.controles, estControle)
	) &&
	tableauDe(
		v.ignorees,
		(i): i is { paiement: Uuid; ligne: number; code: string } =>
			estObjet(i) && estId(i.paiement) && estPositif(i.ligne) && estCode(i.code)
	) &&
	tableauDe(
		v.avertissements,
		(a): a is { code: string } =>
			estObjet(a) &&
			estId(a.ligne_releve) &&
			estId(a.brouillon) &&
			estCode(a.champ) &&
			estCode(a.code)
	);

/**
 * Propose des brouillons (jamais validés) : sans `operations`, chaque ligne reconnue sans proposition en cours,
 * seule. Refus 409 tant que le compte d'un rôle utilisé n'est pas désigné (`prelevement_compte_non_designe`).
 */
export function proposerPrelevements(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	importId: string,
	operations?: readonly CorpsOperation[]
): Promise<PropositionsPrelevement> {
	const corps =
		operations === undefined
			? {}
			: {
					operations: operations.map((o) => ({
						paiement: identifiant(o.paiement),
						prelevements: (o.prelevements ?? []).map((p) => ({
							code: p.code,
							ligne: identifiant(p.ligne)
						})),
						frais: (o.frais ?? []).map(identifiant)
					}))
				};
	return api.muter(
		'POST',
		`${base(cabinet, dossier)}/imports/${identifiant(importId)}/propositions`,
		estPropositionsPrelevement,
		corps
	);
}

export interface PropositionInscrite {
	id: Uuid;
	import: Uuid;
	brouillon: Uuid;
	/** État du brouillon : valeur du serveur. */
	etat: string;
	regle: Uuid;
	regle_version: number;
	parametrage_version: number;
	version_parametres: string | null;
	cree_par: Uuid;
	cree_le: string;
	lignes: LigneOperation[];
	controles: {
		code: string;
		statut: string;
		motif: string | null;
		exoneration: string | null;
		exoneration_retenue: boolean | null;
		assiette: string;
		attendu_avant_arrondi: string | null;
		attendu: string | null;
		lu: string;
	}[];
}

export interface PagePropositions {
	propositions: PropositionInscrite[];
	suivant: string | null;
}

export const estPagePropositions: Garde<PagePropositions> = (v): v is PagePropositions =>
	estObjet(v) &&
	tableauDe(
		v.propositions,
		(p): p is PropositionInscrite =>
			estObjet(p) &&
			estId(p.id) &&
			estId(p.import) &&
			estId(p.brouillon) &&
			estCode(p.etat) &&
			estId(p.regle) &&
			estPositif(p.regle_version) &&
			estPositif(p.parametrage_version) &&
			estTexteNul(p.version_parametres) &&
			estId(p.cree_par) &&
			estInstant(p.cree_le) &&
			tableauDe(p.lignes, estLigneOperation) &&
			tableauDe(
				p.controles,
				(c): c is { code: string } =>
					estObjet(c) &&
					typeof c.code === 'string' &&
					estCode(c.statut) &&
					(c.motif === null || estCode(c.motif)) &&
					(c.exoneration === null || typeof c.exoneration === 'string') &&
					(c.exoneration_retenue === null || typeof c.exoneration_retenue === 'boolean') &&
					estSigne(c.assiette) &&
					estSigneNul(c.attendu_avant_arrondi) &&
					estSigneNul(c.attendu) &&
					estSigne(c.lu)
			)
	) &&
	curseurOuNul(v.suivant);

export function listerPropositionsPrelevement(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	importId?: string,
	apres?: string
): Promise<PagePropositions> {
	return api.lire(
		`${base(cabinet, dossier)}/propositions${requete([
			['import', importId === undefined ? undefined : identifiant(importId)],
			['limite', 50],
			['apres', apres === undefined ? undefined : identifiant(apres)]
		])}`,
		estPagePropositions
	);
}

/** Motifs de refus des prélèvements, avec leur statut (`erreur.rs`) ; chacun a son message. */
export const MOTIFS_PRELEVEMENTS = [
	['prelevement_regle_invalide', 422],
	['prelevement_operation_invalide', 422],
	['prelevement_compte_invalide', 422],
	['prelevement_compte_non_designe', 409],
	['prelevement_aucune_proposition', 409],
	['prelevement_regle_versions_max', 409]
] as const;
