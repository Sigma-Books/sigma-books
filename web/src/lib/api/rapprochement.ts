// Rapprochement bancaire : pointage manuel et partiel, suggestions, rupture, état à une date, figement
// et états figés. Types, gardes et appels des routes `…/dossiers/{dossier}/rapprochement/…`
// (`crates/api/src/serveur/routes/rapprochement.rs`, `rapprochement/etat.rs`, ADR 0034 point 9 et amendements).
//
// Le serveur décide de tout : règles du pointage (même compte, signe, résiduel, somme égale des deux
// côtés), niveaux des suggestions (certain, probable, possible, à justifier : spec §9.4), état à une
// date (écart, suspens, avertissements), figement. L'interface met en forme la demande et affiche la
// réponse ; les montants restent des chaînes décimales exactes (signées : positif = entrée d'argent).

import { estDateIso } from '../dates.ts';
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
	estTexte,
	estTexteNul,
	identifiant,
	racine,
	requete
} from './commun-tresorerie.ts';
import { tableauDe } from './gardes.ts';
import type { Garde, Uuid } from './types.ts';

const base = (cabinet: Uuid, dossier: Uuid, compte: string) =>
	`${racine(cabinet, dossier)}/rapprochement/comptes/${identifiant(compte)}`;

const estPositif = (v: unknown): v is number => entier(v) && v >= 0;
const estEmpreinte = (v: unknown): v is string => typeof v === 'string' && /^[0-9a-f]{64}$/.test(v);
const estPosition = (v: unknown): v is number => entier(v) && v >= 1;
const estCodes = (v: unknown): v is string[] => tableauDe(v, estCode);

// --- Pointages --------------------------------------------------------------------------------

export interface LienReleve {
	ligne: Uuid;
	montant: string;
	/** Résiduel de la ligne après le pointage (réponses de création et de rupture). */
	residuel?: string;
}

export interface LienEcriture {
	ecriture: Uuid;
	position: number;
	montant: string;
	residuel?: string;
}

export interface RupturePointage {
	id: Uuid;
	rang: number;
	date: string;
	auteur: Uuid;
	motif: string;
}

export type OriginePointage = 'manuelle' | 'proposition_validee';

export interface Pointage {
	id: Uuid;
	compte_tresorerie: Uuid;
	rang: number;
	date: string;
	origine: OriginePointage;
	auteur: Uuid;
	/** Somme des liens d'un côté (égale à celle de l'autre). */
	montant: string;
	releve: LienReleve[];
	ecritures: LienEcriture[];
	rupture: RupturePointage | null;
}

export type PointageCree = Pointage & { partiel: boolean; avertissements: string[] };

export interface RuptureCreee {
	id: Uuid;
	pointage: Uuid;
	compte_tresorerie: Uuid;
	rang: number;
	date: string;
	releve: LienReleve[];
	ecritures: LienEcriture[];
	avertissements: string[];
}

export interface PagePointages {
	compte_tresorerie: Uuid;
	pointages: Pointage[];
	/** Rang après lequel reprendre (`apres`), `null` à la dernière page. */
	suivant: number | null;
}

const estLienReleve = (v: unknown): v is LienReleve =>
	estObjet(v) &&
	estId(v.ligne) &&
	estSigne(v.montant) &&
	(v.residuel === undefined || estSigne(v.residuel));

const estLienEcriture = (v: unknown): v is LienEcriture =>
	estObjet(v) &&
	estId(v.ecriture) &&
	estPosition(v.position) &&
	estSigne(v.montant) &&
	(v.residuel === undefined || estSigne(v.residuel));

const estRupture = (v: unknown): v is RupturePointage =>
	estObjet(v) &&
	estId(v.id) &&
	estPositif(v.rang) &&
	estDate(v.date) &&
	estId(v.auteur) &&
	estTexte(v.motif);

export const estPointage = (v: unknown): v is Pointage =>
	estObjet(v) &&
	estId(v.id) &&
	estId(v.compte_tresorerie) &&
	estPositif(v.rang) &&
	estDate(v.date) &&
	(v.origine === 'manuelle' || v.origine === 'proposition_validee') &&
	estId(v.auteur) &&
	estSigne(v.montant) &&
	tableauDe(v.releve, estLienReleve) &&
	tableauDe(v.ecritures, estLienEcriture) &&
	(v.rupture === null || estRupture(v.rupture));

export const estPointageCree: Garde<PointageCree> = (v): v is PointageCree =>
	estPointage(v) &&
	typeof (v as unknown as { partiel?: unknown }).partiel === 'boolean' &&
	estCodes((v as unknown as { avertissements?: unknown }).avertissements);

export const estRuptureCreee: Garde<RuptureCreee> = (v): v is RuptureCreee =>
	estObjet(v) &&
	estId(v.id) &&
	estId(v.pointage) &&
	estId(v.compte_tresorerie) &&
	estPositif(v.rang) &&
	estDate(v.date) &&
	tableauDe(v.releve, estLienReleve) &&
	tableauDe(v.ecritures, estLienEcriture) &&
	estCodes(v.avertissements);

export const estPagePointages: Garde<PagePointages> = (v): v is PagePointages =>
	estObjet(v) &&
	estId(v.compte_tresorerie) &&
	tableauDe(v.pointages, estPointage) &&
	(v.suivant === null || estPositif(v.suivant));

/** Lien d'un pointage : sans `montant`, la ligne entre pour tout son résiduel (le serveur le calcule). */
export interface CorpsPointage {
	releve: { ligne: string; montant?: string }[];
	ecritures: { ecriture: string; position: number; montant?: string }[];
}

/** Longueur maximale d'un motif de rupture, en octets (le serveur refuse au-delà). */
export const MOTIF_RUPTURE_OCTETS_MAX = 400;

export const POINTAGES_PAR_PAGE = 100;

export function listerPointages(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte: string,
	apres?: number
): Promise<PagePointages> {
	if (apres !== undefined && !estPositif(apres)) throw new TypeError('curseur');
	return api.lire(
		`${base(cabinet, dossier, compte)}/pointages${requete([
			['limite', POINTAGES_PAR_PAGE],
			['apres', apres]
		])}`,
		estPagePointages
	);
}

/** Pointage manuel, partiel si un montant de lien est donné : le serveur contrôle tout et rend le résiduel. */
export function pointer(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte: string,
	corps: CorpsPointage
): Promise<PointageCree> {
	return api.muter('POST', `${base(cabinet, dossier, compte)}/pointages`, estPointageCree, {
		releve: corps.releve.map((l) => ({
			ligne: identifiant(l.ligne),
			...(l.montant === undefined ? {} : { montant: l.montant })
		})),
		ecritures: corps.ecritures.map((e) => ({
			ecriture: identifiant(e.ecriture),
			position: e.position,
			...(e.montant === undefined ? {} : { montant: e.montant })
		}))
	});
}

/** Rupture d'un pointage : ajoutée (jamais une suppression), avec son motif ; avertit si l'état est figé. */
export function rompre(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	pointage: string,
	motif: string
): Promise<RuptureCreee> {
	return api.muter(
		'POST',
		`${racine(cabinet, dossier)}/rapprochement/pointages/${identifiant(pointage)}/rupture`,
		estRuptureCreee,
		{ motif: motif.trim() }
	);
}

// --- Pointage des propositions validées -------------------------------------------------------

export interface PointageProposition {
	pointage: Uuid;
	rang: number;
	ligne_releve: Uuid;
	ecriture: Uuid;
	position: number;
	montant: string;
}

export interface PropositionsPointees {
	pointages: PointageProposition[];
	ignorees: { ligne_releve: Uuid; code: string }[];
}

export const estPropositionsPointees: Garde<PropositionsPointees> = (
	v
): v is PropositionsPointees =>
	estObjet(v) &&
	tableauDe(
		v.pointages,
		(p): p is PointageProposition =>
			estObjet(p) &&
			estId(p.pointage) &&
			estPositif(p.rang) &&
			estId(p.ligne_releve) &&
			estId(p.ecriture) &&
			estPosition(p.position) &&
			estSigne(p.montant)
	) &&
	tableauDe(
		v.ignorees,
		(i): i is { ligne_releve: Uuid; code: string } =>
			estObjet(i) && estId(i.ligne_releve) && estCode(i.code)
	);

/**
 * Pointe les propositions de relevé devenues des écritures validées (route explicite). Sans `lignes`,
 * toutes les lignes concernées ; 409 `pointage_aucune_proposition` si aucune ne peut l'être.
 */
export function pointerPropositions(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte: string,
	lignes?: readonly string[]
): Promise<PropositionsPointees> {
	return api.muter(
		'POST',
		`${base(cabinet, dossier, compte)}/pointages/propositions`,
		estPropositionsPointees,
		lignes === undefined ? {} : { lignes: lignes.map(identifiant) }
	);
}

// --- Suggestions et lignes comptables ---------------------------------------------------------

export type NiveauSuggestion = 'certain' | 'probable' | 'possible';
export type NiveauLigne = NiveauSuggestion | 'a_justifier';
export const NIVEAUX_LIGNE: readonly NiveauLigne[] = [
	'certain',
	'probable',
	'possible',
	'a_justifier'
];

export interface LigneReleveARapprocher {
	id: Uuid;
	date: string;
	/** Libellé du fichier : texte libre, à afficher comme texte (jamais `{@html}`). */
	libelle: string;
	reference: string | null;
	montant: string;
	residuel: string;
	alertes: { champ: string; code: string }[];
}

export interface Candidat {
	ecriture: Uuid;
	position: number;
	numero: string;
	date: string;
	libelle: string;
	residuel: string;
	niveau: NiveauSuggestion;
	/** Montant que le lien proposerait (signé), calculé par le serveur. */
	montant_propose: string;
}

export interface Suggestion {
	ligne: LigneReleveARapprocher;
	tiers: Uuid | null;
	niveau: NiveauLigne;
	candidats: Candidat[];
}

export interface PageSuggestions {
	compte_tresorerie: Uuid;
	lignes: Suggestion[];
	suivant: string | null;
	candidats_tronques: boolean;
}

const estNiveauLigne = (v: unknown): v is NiveauLigne =>
	typeof v === 'string' && (NIVEAUX_LIGNE as readonly string[]).includes(v);

const estLigneARapprocher = (v: unknown): v is LigneReleveARapprocher =>
	estObjet(v) &&
	estId(v.id) &&
	estDate(v.date) &&
	estTexte(v.libelle) &&
	estTexteNul(v.reference) &&
	estSigne(v.montant) &&
	estSigne(v.residuel) &&
	tableauDe(
		v.alertes,
		(a): a is { champ: string; code: string } => estObjet(a) && estCode(a.champ) && estCode(a.code)
	);

const estCandidat = (v: unknown): v is Candidat =>
	estObjet(v) &&
	estId(v.ecriture) &&
	estPosition(v.position) &&
	estTexte(v.numero) &&
	estDate(v.date) &&
	estTexte(v.libelle) &&
	estSigne(v.residuel) &&
	estNiveauLigne(v.niveau) &&
	v.niveau !== 'a_justifier' &&
	estSigne(v.montant_propose);

export const estPageSuggestions: Garde<PageSuggestions> = (v): v is PageSuggestions =>
	estObjet(v) &&
	estId(v.compte_tresorerie) &&
	tableauDe(
		v.lignes,
		(s): s is Suggestion =>
			estObjet(s) &&
			estLigneARapprocher(s.ligne) &&
			(s.tiers === null || estId(s.tiers)) &&
			estNiveauLigne(s.niveau) &&
			tableauDe(s.candidats, estCandidat)
	) &&
	curseurOuNul(v.suivant) &&
	typeof v.candidats_tronques === 'boolean';

export interface LigneComptable {
	ecriture: Uuid;
	position: number;
	numero: string;
	date: string;
	libelle: string;
	montant: string;
	residuel: string;
}

export interface PageLignesComptables {
	compte_tresorerie: Uuid;
	lignes: LigneComptable[];
	suivant: string | null;
}

export const estPageLignesComptables: Garde<PageLignesComptables> = (
	v
): v is PageLignesComptables =>
	estObjet(v) &&
	estId(v.compte_tresorerie) &&
	tableauDe(
		v.lignes,
		(l): l is LigneComptable =>
			estObjet(l) &&
			estId(l.ecriture) &&
			estPosition(l.position) &&
			estTexte(l.numero) &&
			estDate(l.date) &&
			estTexte(l.libelle) &&
			estSigne(l.montant) &&
			estSigne(l.residuel)
	) &&
	curseurOuNul(v.suivant);

/** Curseur d'une page de suggestions : `AAAA-MM-JJ_<uuid>` (rendu par le serveur) ; sinon refusé. */
const CURSEUR_SUGGESTIONS = /^\d{4}-\d{2}-\d{2}_[0-9a-f-]{36}$/;

function parametresPage(limite: number, apres: string | undefined, forme: RegExp): string {
	if (apres !== undefined && !forme.test(apres)) throw new TypeError('curseur');
	return requete([
		['limite', limite],
		['apres', apres]
	]);
}

export const SUGGESTIONS_PAR_PAGE = 50;
export const LIGNES_COMPTABLES_PAR_PAGE = 200;

/** Lignes de relevé non entièrement pointées, avec leurs candidats par niveau (lecture seule : rien n'est pointé). */
export function lireSuggestions(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte: string,
	apres?: string
): Promise<PageSuggestions> {
	return api.lire(
		`${base(cabinet, dossier, compte)}/suggestions${parametresPage(SUGGESTIONS_PAR_PAGE, apres, CURSEUR_SUGGESTIONS)}`,
		estPageSuggestions
	);
}

/** Lignes d'écriture validées du compte, non entièrement pointées (la colonne comptable du pointage manuel). */
export function lireLignesComptables(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte: string,
	apres?: string
): Promise<PageLignesComptables> {
	return api.lire(
		`${base(cabinet, dossier, compte)}/lignes-comptables${parametresPage(LIGNES_COMPTABLES_PAR_PAGE, apres, /^[0-9A-Za-z_-]{1,80}$/)}`,
		estPageLignesComptables
	);
}

// --- État à une date, figement ----------------------------------------------------------------

export interface SuspensReleve {
	ligne: Uuid;
	date: string;
	libelle: string;
	reference: string | null;
	montant: string;
	/** Partie non pointée de la ligne à la date de l'état. */
	non_pointe: string;
	alertes: { champ: string; code: string }[];
}

export interface SuspensComptable {
	ecriture: Uuid;
	position: number;
	numero: string;
	date: string;
	montant: string;
	non_pointe: string;
}

export interface EtatRapprochement {
	compte_tresorerie: Uuid;
	compte: string;
	devise: string;
	date: string;
	depart: string | null;
	rang_registre: number;
	rang_imports: number;
	rang_chaine: number;
	ouverture: { releve: string; releve_source: string; comptable: string };
	solde_releve: string;
	solde_comptable: string;
	non_pointe_releve: string;
	non_pointe_comptable: string;
	/** Écart = ouverture comptable moins ouverture du relevé : nul si les ouvertures concordent. */
	ecart: string;
	ecart_nul: boolean;
	releves: Uuid[];
	qualite_releve: string;
	suspens_releve: SuspensReleve[];
	suspens_comptable: SuspensComptable[];
	avertissements: string[];
}

export type EtatFigement = EtatRapprochement & {
	id: Uuid;
	piece: Uuid;
	empreinte: string;
	calcule_le: string;
};

export interface EtatFige {
	id: Uuid;
	date: string;
	rang_registre: number;
	rang_imports: number;
	rang_chaine: number;
	ouverture_releve: string;
	ouverture_comptable: string;
	solde_releve: string;
	solde_comptable: string;
	non_pointe_releve: string;
	non_pointe_comptable: string;
	ecart: string;
	ecart_nul: boolean;
	suspens_releve: number;
	suspens_comptable: number;
	piece: Uuid;
	empreinte: string;
	fige_par: Uuid;
	fige_le: string;
}

export interface PageEtatsFiges {
	compte_tresorerie: Uuid;
	etats: EtatFige[];
	suivant: string | null;
}

const estAlertes = (v: unknown): v is { champ: string; code: string }[] =>
	tableauDe(
		v,
		(a): a is { champ: string; code: string } => estObjet(a) && estCode(a.champ) && estCode(a.code)
	);

export function estEtatRapprochement(v: unknown): v is EtatRapprochement {
	return (
		estObjet(v) &&
		estId(v.compte_tresorerie) &&
		estNumero(v.compte) &&
		estTexte(v.devise) &&
		estDate(v.date) &&
		(v.depart === null || estDate(v.depart)) &&
		estPositif(v.rang_registre) &&
		estPositif(v.rang_imports) &&
		estPositif(v.rang_chaine) &&
		estObjet(v.ouverture) &&
		estSigne(v.ouverture.releve) &&
		estCode(v.ouverture.releve_source) &&
		estSigne(v.ouverture.comptable) &&
		estSigne(v.solde_releve) &&
		estSigne(v.solde_comptable) &&
		estSigne(v.non_pointe_releve) &&
		estSigne(v.non_pointe_comptable) &&
		estSigne(v.ecart) &&
		typeof v.ecart_nul === 'boolean' &&
		tableauDe(v.releves, (r): r is Uuid => estId(r)) &&
		typeof v.qualite_releve === 'string' &&
		/^[a-z0-9_-]{1,64}$/.test(v.qualite_releve) &&
		tableauDe(
			v.suspens_releve,
			(s): s is SuspensReleve =>
				estObjet(s) &&
				estId(s.ligne) &&
				estDate(s.date) &&
				estTexte(s.libelle) &&
				estTexteNul(s.reference) &&
				estSigne(s.montant) &&
				estSigne(s.non_pointe) &&
				estAlertes(s.alertes)
		) &&
		tableauDe(
			v.suspens_comptable,
			(s): s is SuspensComptable =>
				estObjet(s) &&
				estId(s.ecriture) &&
				estPosition(s.position) &&
				estTexte(s.numero) &&
				estDate(s.date) &&
				estSigne(s.montant) &&
				estSigne(s.non_pointe)
		) &&
		estCodes(v.avertissements)
	);
}

export const estEtatFigement: Garde<EtatFigement> = (v): v is EtatFigement =>
	estEtatRapprochement(v) &&
	estId((v as unknown as { id?: unknown }).id) &&
	estId((v as unknown as { piece?: unknown }).piece) &&
	estEmpreinte((v as unknown as { empreinte?: unknown }).empreinte) &&
	estInstant((v as unknown as { calcule_le?: unknown }).calcule_le);

const estEtatFige = (v: unknown): v is EtatFige =>
	estObjet(v) &&
	estId(v.id) &&
	estDate(v.date) &&
	estPositif(v.rang_registre) &&
	estPositif(v.rang_imports) &&
	estPositif(v.rang_chaine) &&
	estSigne(v.ouverture_releve) &&
	estSigne(v.ouverture_comptable) &&
	estSigne(v.solde_releve) &&
	estSigne(v.solde_comptable) &&
	estSigne(v.non_pointe_releve) &&
	estSigne(v.non_pointe_comptable) &&
	estSigne(v.ecart) &&
	typeof v.ecart_nul === 'boolean' &&
	estPositif(v.suspens_releve) &&
	estPositif(v.suspens_comptable) &&
	estId(v.piece) &&
	estEmpreinte(v.empreinte) &&
	estId(v.fige_par) &&
	estInstant(v.fige_le);

export const estPageEtatsFiges: Garde<PageEtatsFiges> = (v): v is PageEtatsFiges =>
	estObjet(v) &&
	estId(v.compte_tresorerie) &&
	tableauDe(v.etats, estEtatFige) &&
	curseurOuNul(v.suivant);

/** État à la date (défaut : le jour du dossier, décidé par le serveur) : lecture seule, rien n'est figé. */
export function lireEtat(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte: string,
	date?: string
): Promise<EtatRapprochement> {
	if (date !== undefined && !estDateIso(date)) throw new TypeError('date');
	return api.lire(
		`${base(cabinet, dossier, compte)}/etat${requete([['date', date]])}`,
		estEtatRapprochement
	);
}

/** Fige l'état à la date (administrateur et valideur : le serveur décide) en pièce interne, ajout seul. */
export function figerEtat(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte: string,
	date: string
): Promise<EtatFigement> {
	if (!estDateIso(date)) throw new TypeError('date');
	return api.muter('POST', `${base(cabinet, dossier, compte)}/etats`, estEtatFigement, { date });
}

export function listerEtatsFiges(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte: string,
	apres?: string
): Promise<PageEtatsFiges> {
	if (apres !== undefined && !/^[0-9A-Za-z_-]{1,80}$/.test(apres)) throw new TypeError('curseur');
	return api.lire(
		`${base(cabinet, dossier, compte)}/etats${requete([['apres', apres]])}`,
		estPageEtatsFiges
	);
}

/** Motifs de refus du rapprochement, avec leur statut (`erreur.rs`) ; chacun a son message. */
export const MOTIFS_RAPPROCHEMENT = [
	['pointage_ligne_inconnue', 422],
	['pointage_autre_compte', 422],
	['pointage_ligne_en_double', 422],
	['pointage_selection_vide', 422],
	['pointage_montant_invalide', 422],
	['pointage_desequilibre', 422],
	['pointage_trop_de_lignes', 422],
	['pointage_motif_invalide', 422],
	['pointage_devise_differente', 422],
	['etat_rapprochement_date_future', 422],
	['pointage_ligne_deja_pointee', 409],
	['pointage_residuel_depasse', 409],
	['pointage_deja_rompu', 409],
	['pointage_aucune_proposition', 409],
	['etat_rapprochement_trop_volumineux', 409]
] as const;
