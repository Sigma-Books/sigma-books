<!--
	File de validation (L4, PR 16b ; L4-32) : les propositions de l'IA au brouillard, groupées par
	pièce, avec l'image rasterisée de la pièce à côté de l'écriture proposée, le niveau de confiance
	et ses raisons, les alertes et les doublons proposés. Actions : valider (une écriture), corriger
	(écran de saisie du brouillon), décider d'un doublon, rejeter (motif obligatoire) puis retraiter la pièce. Le lot des « élevés » est la PR 16c.

	Le serveur décide de tout (niveau, éligibilité, droits). **Tout ce qui vient d'un document ou du
	modèle (libellé, raisons, alertes) est du texte** : aucune injection de HTML. L'image est un `<img>` de la
	route de l'API (même origine), jamais le PDF d'origine ni une adresse de stockage.
-->
<script lang="ts">
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { onMount, tick } from 'svelte';
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import { lireBrouillon, type Brouillon } from '#lib/api/brouillard.ts';
	import {
		listerDoublons,
		listerFile,
		listerPages,
		type DecisionPaire,
		type Doublon,
		type PageFile,
		type PageImage,
		type Proposition
	} from '#lib/api/file-validation.ts';
	import { lireUuid, type Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import { executerSensible } from '#lib/reauthentification.svelte.ts';
	import { ROLES_SAISIE, ROLES_VALIDATION_LOT } from '#lib/contexte-dossier.ts';
	import { afficherDate } from '#lib/dates.ts';
	import {
		actionFile,
		aPlat,
		basculer,
		figerLot,
		lotInchange,
		messageLotChange,
		messageSansLot,
		type LotFige,
		choisirLot,
		cibleFocus,
		classeNiveau,
		grouperParPiece,
		libelleNiveau,
		refusLisibles,
		peutValider,
		propositionsDuLot,
		selectionnable,
		refusDeMotif,
		voisine
	} from '#lib/file-validation.ts';
	import {
		decisionDoublon,
		motifApres,
		proposerRechargement,
		rejetProposition,
		retraitementPiece,
		validationLotEleves,
		validerEcriture,
		type IssueLot,
		type Verrou
	} from '#lib/file-validation-actions.ts';
	import { formaterMontant } from '#lib/montants.ts';
	import type { Regional } from '#lib/regional.ts';
	import MessageErreur from '../MessageErreur.svelte';
	import MessageMetier from '../MessageMetier.svelte';
	import BarreLot from './BarreLot.svelte';
	import DetailProposition from './DetailProposition.svelte';
	import PieceRejetee from './PieceRejetee.svelte';
	import ResultatLot from './ResultatLot.svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		/** Devise, échelle et locale du dossier : montants et dates affichés. */
		regional: Regional;
		role: string;
		initiale: PageFile;
	}

	let { cabinet, dossier, regional, role, initiale }: Props = $props();

	// svelte-ignore state_referenced_locally
	let propositions = $state<Proposition[]>(initiale.propositions);
	// svelte-ignore state_referenced_locally
	let suivant = $state<string | null>(initiale.suivant ?? null);
	// svelte-ignore state_referenced_locally
	let plafondLot = $state(initiale.limites.lot_eleves_max);
	let erreurListe = $state<ErreurApi | null>(null);
	let choisie = $state<string | null>(null);

	// Détail de la proposition choisie : chaque partie se charge et échoue séparément.
	let brouillon = $state<Brouillon | null>(null);
	let erreurBrouillon = $state<ErreurApi | null>(null);
	let pages = $state<PageImage[] | null>(null);
	let erreurPages = $state<ErreurApi | null>(null);
	let doublons = $state<Doublon[] | null>(null);
	let erreurDoublons = $state<ErreurApi | null>(null);
	let chargement = $state(false);
	let numeroPage = $state(1);
	/** Compte les chargements : une réponse d'une sélection périmée est ignorée. */
	let generation = 0;

	/** Un seul envoi à la fois (double clic, touche répétée) ; `enCours` n'en est que le reflet. */
	const verrou: Verrou = { pris: false };
	let enCours = $state(false);
	let erreurAction = $state<ErreurApi | null>(null);
	let info = $state<{ numero: string; id: string } | null>(null);
	let motif = $state('');
	/** Pièce renvoyée au traitement manuel par un rejet : proposée au retraitement (motif propre). */
	let rejetee = $state<{ piece: Uuid; rejeu: boolean } | null>(null);
	let motifRetraitement = $state('');
	let retraitee = $state(false);
	/** Confirmation du rejet ouverte : tous les raccourcis de la file sont suspendus. */
	let confirmationRejet = $state(false);

	// Lot des « élevés » : sélection (jamais implicite), confirmation explicite, résultat.
	let selection = $state<string[]>([]);
	/** Lot figé à l'ouverture de la confirmation : ce qui est lu est ce qui part. */
	let lotFige = $state.raw<LotFige | null>(null);
	const confirmationLot = $derived(lotFige !== null);
	let messageLot = $state<string | null>(null);
	let erreurLot = $state<ErreurApi | null>(null);
	let laissees = $state(0);
	let succesLot = $state<{ valides: number; deja_valides: number } | null>(null);
	let refusLot = $state<{ libelle: string | null; motifs: string[] }[] | null>(null);
	const duLot = $derived(propositionsDuLot(propositions, selection));
	const eligibles = $derived(propositions.filter(selectionnable).length);

	const peutAgir = $derived(ROLES_SAISIE.includes(role));
	const peutLot = $derived(ROLES_VALIDATION_LOT.includes(role));
	const valideur = $derived(peutValider(role));
	const groupes = $derived(grouperParPiece(propositions));
	const plat = $derived(aPlat(groupes));
	const courante = $derived(propositions.find((p) => p.brouillon === choisie) ?? null);

	async function choisir(id: string | null): Promise<void> {
		choisie = id;
		const g = ++generation;
		brouillon = null;
		erreurBrouillon = null;
		pages = null;
		erreurPages = null;
		doublons = null;
		erreurDoublons = null;
		numeroPage = 1;
		erreurAction = null;
		motif = '';
		confirmationRejet = false;
		const p = propositions.find((x) => x.brouillon === id);
		const idBrouillon = id === null ? null : lireUuid(id);
		if (p === undefined || idBrouillon === null) return;
		if (typeof document !== 'undefined') {
			document.getElementById(`proposition-${idBrouillon}`)?.scrollIntoView({ block: 'nearest' });
		}
		chargement = true;
		const piece = p.piece === null ? null : lireUuid(p.piece);
		async function lire<T>(
			travail: () => Promise<T>,
			poser: (v: T) => void,
			echec: (e: ErreurApi) => void
		): Promise<void> {
			try {
				const v = await travail();
				if (g === generation) poser(v);
			} catch (e) {
				if (!(e instanceof ErreurApi)) throw e;
				if (g === generation) echec(e);
			}
		}
		await Promise.all([
			lire(
				() => lireBrouillon(api, cabinet, dossier, idBrouillon),
				(v) => (brouillon = v),
				(e) => (erreurBrouillon = e)
			),
			...(piece === null
				? []
				: [
						lire(
							() => listerPages(api, cabinet, dossier, piece),
							(v) => (pages = v),
							(e) => (erreurPages = e)
						),
						lire(
							() => listerDoublons(api, cabinet, dossier, piece),
							(v) => (doublons = v),
							(e) => (erreurDoublons = e)
						)
					])
		]);
		if (g === generation) chargement = false;
	}

	onMount(() => {
		if (plat.length > 0) void choisir(plat[0].brouillon);
	});

	function deplacer(delta: 1 | -1): void {
		const i = voisine(plat, choisie, delta);
		if (i >= 0) void choisir(plat[i].brouillon);
	}

	async function chargerSuite(): Promise<void> {
		if (suivant === null || confirmationLot) return;
		erreurListe = null;
		try {
			const page = await listerFile(api, cabinet, dossier, suivant);
			const connus = new Set(propositions.map((p) => p.brouillon));
			propositions = [
				...propositions,
				...page.propositions.filter((p) => !connus.has(p.brouillon))
			];
			suivant = page.suivant ?? null;
			plafondLot = page.limites.lot_eleves_max;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreurListe = e;
		}
	}

	/** Valide l'écriture **affichée** (sa version : celle de l'écriture lue, pas celle de la liste). */
	async function valider(): Promise<void> {
		const b = brouillon;
		if (b === null || chargement || !valideur || confirmationRejet || confirmationLot) return;
		erreurAction = null;
		info = null;
		retraitee = false;
		enCours = true;
		const issue = await validerEcriture(api, cabinet, dossier, b, verrou);
		enCours = false;
		if (issue.statut === 'refusee') erreurAction = issue.erreur;
		if (issue.statut !== 'fait') return;
		const i = plat.findIndex((p) => p.brouillon === b.id);
		propositions = propositions.filter((p) => p.brouillon !== b.id);
		const reste = aPlat(grouperParPiece(propositions));
		info = { numero: issue.valeur.numero, id: issue.valeur.id };
		void choisir(reste[Math.min(i, reste.length - 1)]?.brouillon ?? null);
		// Le bouton qui avait le focus disparaît : le focus passe à la proposition suivante.
		await tick();
		document.getElementById(cibleFocus(reste, i))?.focus();
	}

	/** Rejette la proposition **affichée** (sa version) ; la saisie du motif est gardée si le serveur refuse. */
	async function rejeter(motifRejet: string): Promise<void> {
		const b = brouillon;
		const p = courante;
		const piece = p?.piece == null ? null : lireUuid(p.piece);
		if (b === null || p === null || chargement || !peutAgir || confirmationLot) return;
		erreurAction = null;
		info = null;
		retraitee = false;
		enCours = true;
		const issue = await rejetProposition(api, cabinet, dossier, b, motifRejet, verrou);
		enCours = false;
		if (issue.statut === 'refusee') erreurAction = issue.erreur;
		if (issue.statut !== 'fait') return;
		const i = plat.findIndex((x) => x.brouillon === b.id);
		propositions = propositions.filter((x) => x.brouillon !== b.id);
		const reste = aPlat(grouperParPiece(propositions));
		const retraitable = issue.valeur.piece ?? piece;
		rejetee =
			retraitable === null ? null : { piece: retraitable, rejeu: issue.valeur.deja_rejetee };
		motifRetraitement = '';
		void choisir(reste[Math.min(i, reste.length - 1)]?.brouillon ?? null);
		// Le bouton qui avait le focus disparaît : voisine si elle existe, sinon l'invitation à retraiter.
		await tick();
		const cible = reste.length === 0 && rejetee !== null ? 'piece-rejetee' : cibleFocus(reste, i);
		document.getElementById(cible)?.focus();
	}

	/** Relance le traitement de la pièce rejetée ; le motif reste saisi si le serveur refuse. */
	async function retraiter(): Promise<void> {
		const r = rejetee;
		if (r === null || !peutAgir || confirmationLot) return;
		erreurAction = null;
		info = null;
		retraitee = false;
		enCours = true;
		const issue = await retraitementPiece(
			api,
			cabinet,
			dossier,
			r.piece,
			motifRetraitement.trim(),
			verrou
		);
		enCours = false;
		motifRetraitement = motifApres(issue, motifRetraitement);
		if (issue.statut === 'refusee') erreurAction = issue.erreur;
		if (issue.statut !== 'fait') return;
		rejetee = null;
		retraitee = true;
		await tick();
		document.getElementById('resultat-retraitement')?.focus();
	}

	function basculerLot(p: Proposition): void {
		messageLot = null;
		laissees = 0;
		selection = basculer(selection, p, plafondLot);
	}

	function toutSelectionner(): void {
		messageLot = null;
		const { ids, laissees: reste } = choisirLot(aPlat(grouperParPiece(propositions)), plafondLot);
		selection = ids;
		laissees = reste;
	}

	function viderSelection(): void {
		messageLot = null;
		selection = [];
		laissees = 0;
	}

	/** Ouvre la confirmation : le lot est **figé** ici (nombre, montants, versions). */
	async function demanderLot(): Promise<void> {
		if (!peutLot || enCours || confirmationLot) return;
		erreurAction = null;
		erreurLot = null;
		info = null;
		succesLot = null;
		refusLot = null;
		messageLot = null;
		const figer = figerLot(duLot, regional.devise, plafondLot);
		if ('raison' in figer) {
			messageLot = messageSansLot(figer.raison);
			return;
		}
		lotFige = figer.lot;
		await tick();
		document.getElementById('confirmation-lot')?.focus();
	}

	async function annulerLot(): Promise<void> {
		lotFige = null;
		await tick();
		document.getElementById('bouton-lot')?.focus();
	}

	// La confirmation ne survit jamais à un changement du lot affiché ou du plafond : elle se ferme,
	// avec un message, plutôt que de laisser valider autre chose que ce qui a été lu.
	$effect(() => {
		const lot = lotFige;
		if (lot !== null && !lotInchange(lot, duLot, plafondLot)) {
			lotFige = null;
			messageLot = messageLotChange();
		}
	});

	/** Valide **exactement** le lot figé (tout ou rien). La sélection n'est jamais perdue sur un refus. */
	async function confirmerLot(): Promise<void> {
		const lot = lotFige;
		// `enCours` : un second clic pendant le premier envoi (ou sa ré-authentification) ne fait rien.
		if (lot === null || !peutLot || enCours) return;
		if (lot.nombre === 0 || lot.nombre > plafondLot) return;
		erreurAction = null;
		erreurLot = null;
		info = null;
		enCours = true;
		let issue: IssueLot;
		try {
			issue = await validationLotEleves(
				api,
				cabinet,
				dossier,
				lot.elements,
				verrou,
				executerSensible
			);
		} finally {
			enCours = false;
		}
		if (issue.statut === 'ignoree') return;
		lotFige = null;
		if (issue.statut === 'reauthentification_annulee') {
			await tick();
			document.getElementById('bouton-lot')?.focus();
			return;
		}
		if (issue.statut === 'refusee') {
			const e = issue.erreur;
			if (e.statut === 409 && e.detail?.motif === 'lot_refuse') {
				refusLot = refusLisibles(propositions, e.detail.refus);
			} else {
				erreurLot = e;
			}
			await tick();
			document.getElementById(refusLot !== null ? 'resultat-lot' : 'bouton-lot')?.focus();
			return;
		}
		// Accepté : validées et déjà validées quittent la file ; la sélection est vidée.
		const partis = new Set<string>(issue.valeur.elements.map((e) => e.brouillon));
		const i = plat.findIndex((p) => partis.has(p.brouillon));
		propositions = propositions.filter((p) => !partis.has(p.brouillon));
		succesLot = { valides: issue.valeur.valides, deja_valides: issue.valeur.deja_valides };
		selection = [];
		laissees = 0;
		const reste = aPlat(grouperParPiece(propositions));
		void choisir(reste[Math.min(Math.max(i, 0), reste.length - 1)]?.brouillon ?? null);
		await tick();
		document.getElementById('resultat-lot')?.focus();
	}

	async function decider(d: Doublon, decision: DecisionPaire, conservee?: Uuid): Promise<void> {
		const p = courante;
		const piece = p?.piece == null ? null : lireUuid(p.piece);
		const idBrouillon = p === null ? null : lireUuid(p.brouillon);
		if (piece === null || idBrouillon === null || !peutAgir || confirmationLot) return;
		erreurAction = null;
		info = null;
		retraitee = false;
		enCours = true;
		const issue = await decisionDoublon(
			api,
			cabinet,
			dossier,
			piece,
			{ autre: d.autre, couche: d.couche, decision, conservee, motif: motif.trim() },
			verrou
		);
		motif = motifApres(issue, motif);
		if (issue.statut === 'refusee') erreurAction = issue.erreur;
		if (issue.statut === 'fait') {
			try {
				// L'effet (pièce jointe au brouillon, version) est relu, jamais deviné.
				const [b, liste] = await Promise.all([
					lireBrouillon(api, cabinet, dossier, idBrouillon),
					listerDoublons(api, cabinet, dossier, piece)
				]);
				brouillon = b;
				doublons = liste;
				propositions = propositions.map((x) =>
					x.brouillon === b.id
						? {
								...x,
								version: b.version,
								doublons_en_attente: liste.filter((y) => y.decision === null).length
							}
						: x
				);
			} catch (e) {
				if (!(e instanceof ErreurApi)) throw e;
				erreurAction = e;
			}
		}
		enCours = false;
	}

	function surClavier(e: KeyboardEvent): void {
		// Échap ferme la confirmation du lot sans rien valider.
		if (e.key === 'Escape' && confirmationLot) {
			e.preventDefault();
			void annulerLot();
			return;
		}
		const cible = e.target instanceof HTMLElement ? e.target : null;
		const surChamp =
			cible !== null &&
			(cible.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(cible.tagName));
		const action = actionFile({
			key: e.key,
			ctrlKey: e.ctrlKey,
			metaKey: e.metaKey,
			altKey: e.altKey,
			shiftKey: e.shiftKey,
			isComposing: e.isComposing,
			repeat: e.repeat,
			confirmation: confirmationRejet || confirmationLot,
			surChamp
		});
		if (action === null) return;
		e.preventDefault();
		if (action === 'suivante') deplacer(1);
		else if (action === 'precedente') deplacer(-1);
		else if (action === 'page-suivante') allerPage(numeroPage + 1);
		else if (action === 'page-precedente') allerPage(numeroPage - 1);
		else if (action === 'valider') void valider();
		else if (action === 'corriger' && peutAgir && choisie !== null) {
			void goto(resolve(`saisie/?cabinet=${cabinet}&dossier=${dossier}&brouillon=${choisie}`));
		}
	}

	function allerPage(n: number): void {
		if (pages !== null && pages.some((p) => p.page === n)) numeroPage = n;
	}
</script>

<svelte:window onkeydown={surClavier} />

<p class="aide" id="aide-clavier">
	Raccourcis : <kbd>j</kbd> / <kbd>k</kbd> (ou ↓ / ↑) proposition suivante ou précédente,
	<kbd>[</kbd> / <kbd>]</kbd> page de l’image, <kbd>c</kbd> corriger, <kbd>Ctrl</kbd>+<kbd>
		Entrée
	</kbd> valider l’écriture affichée (hors d’un champ de saisie).
</p>

{#if info}
	<div class="message message-succes" role="status">
		<p>
			Écriture validée sous le numéro
			<a href={resolve(`ecriture/?cabinet=${cabinet}&dossier=${dossier}&ecriture=${info.id}`)}>
				{info.numero}
			</a>.
		</p>
	</div>
{/if}
{#if retraitee}
	<div class="message message-succes" role="status" id="resultat-retraitement" tabindex="-1">
		<p>
			Retraitement demandé. Si l’analyse produit une nouvelle proposition, elle apparaîtra dans la
			file :
			<a
				href={resolve(`file-validation/?cabinet=${cabinet}&dossier=${dossier}`)}
				data-sveltekit-reload
			>
				recharger la file
			</a>.
		</p>
	</div>
{/if}
{#if rejetee !== null}
	<PieceRejetee
		rejeu={rejetee.rejeu}
		peutRetraiter={peutAgir}
		enCours={enCours || confirmationLot}
		motif={motifRetraitement}
		surMotif={(texte) => (motifRetraitement = texte)}
		surRetraiter={retraiter}
		surFermer={() => (rejetee = null)}
	/>
{/if}
{#if erreurLot}
	<MessageMetier erreur={erreurLot} contexte="Le lot n’a pas pu être validé." />
{/if}
{#if erreurAction}
	<MessageMetier erreur={erreurAction} contexte="L’action a échoué." />
	{#if refusDeMotif(erreurAction)}
		<p class="message message-erreur" role="alert">
			Le motif est refusé : il doit être non vide, de 1 000 octets au plus, sans caractère de
			contrôle ni caractère invisible (espace de largeur nulle, marque de sens d’écriture…).
			Retapez-le sans copier-coller.
		</p>
	{/if}
	{#if proposerRechargement(erreurAction)}
		<p class="aide">
			<a
				href={resolve(`file-validation/?cabinet=${cabinet}&dossier=${dossier}`)}
				data-sveltekit-reload
			>
				Recharger la file
			</a>
			pour retrouver la version actuelle.
		</p>
	{/if}
{/if}

{#if succesLot !== null || refusLot !== null}
	<ResultatLot
		succes={succesLot}
		refus={refusLot}
		{cabinet}
		{dossier}
		surFermer={() => {
			succesLot = null;
			refusLot = null;
		}}
	/>
{/if}
{#if peutLot && plat.length > 0}
	<BarreLot
		{regional}
		nombre={duLot.length}
		plafond={plafondLot}
		{laissees}
		{eligibles}
		{enCours}
		fige={lotFige}
		message={messageLot}
		surToutSelectionner={toutSelectionner}
		surToutDeselectionner={viderSelection}
		surDemander={demanderLot}
		surConfirmer={confirmerLot}
		surAnnuler={annulerLot}
	/>
{/if}

{#if plat.length === 0}
	<p>Aucune proposition de l’IA n’attend de validation.</p>
{:else}
	<div class="file" inert={confirmationLot}>
		<nav
			class="liste"
			id="liste-propositions"
			tabindex="-1"
			aria-label="Propositions de l’IA, groupées par pièce"
		>
			{#each groupes as g, n (g.piece ?? 'sans-piece')}
				<section aria-labelledby={`groupe-${n}`}>
					<h2 id={`groupe-${n}`}>
						{g.piece === null ? 'Sans pièce' : `Pièce ${n + 1}`}
						<span class="detail">
							({g.propositions.length} proposition{g.propositions.length > 1 ? 's' : ''})
						</span>
					</h2>
					<ul>
						{#each g.propositions as p (p.brouillon)}
							<li class="element">
								{#if peutLot && selectionnable(p)}
									<input
										type="checkbox"
										class="case-lot"
										aria-labelledby={`titre-${p.brouillon}`}
										aria-describedby="etat-lot"
										checked={selection.includes(p.brouillon)}
										disabled={enCours ||
											confirmationLot ||
											(!selection.includes(p.brouillon) && selection.length >= plafondLot)}
										onchange={() => basculerLot(p)}
									/>
								{/if}
								<button
									type="button"
									id={`proposition-${p.brouillon}`}
									class="ligne"
									aria-current={p.brouillon === choisie ? 'true' : undefined}
									onclick={() => choisir(p.brouillon)}
								>
									<span class="ligne-titre texte-externe" id={`titre-${p.brouillon}`} dir="auto">
										{p.libelle}
									</span>
									<span class="detail">
										{afficherDate(p.date, regional)} · {p.journal} · {formaterMontant(
											p.total_debit,
											regional
										)}
									</span>
									<span class="badges">
										<span class={`badge niveau-${classeNiveau(p.niveau)}`}>
											{libelleNiveau(p.niveau)}
										</span>
										{#if p.alertes.length > 0}
											<span class="badge">
												{p.alertes.length} alerte{p.alertes.length > 1 ? 's' : ''}
											</span>
										{/if}
										{#if p.doublons_en_attente > 0}
											<span class="badge">Doublon à décider</span>
										{/if}
										{#if p.a_revoir}<span class="badge">À revoir</span>{/if}
									</span>
								</button>
							</li>
						{/each}
					</ul>
				</section>
			{/each}
			{#if erreurListe}
				<MessageErreur erreur={erreurListe} contexte="La suite n’a pas pu être chargée." />
			{/if}
			{#if suivant !== null}
				<p>
					<button
						type="button"
						class="bouton bouton-secondaire"
						onclick={chargerSuite}
						disabled={confirmationLot}
					>
						Charger la suite
					</button>
				</p>
			{/if}
		</nav>

		<section class="detail-zone" aria-label="Proposition choisie" aria-busy={chargement}>
			{#if courante === null}
				<p>Choisissez une proposition dans la liste.</p>
			{:else}
				{#key courante.brouillon}
					<DetailProposition
						{cabinet}
						{dossier}
						{regional}
						{courante}
						{brouillon}
						{erreurBrouillon}
						{pages}
						{erreurPages}
						{doublons}
						{erreurDoublons}
						{numeroPage}
						{peutAgir}
						peutValider={valideur}
						enCours={enCours || confirmationLot}
						{motif}
						surPage={allerPage}
						surValider={valider}
						surDecision={decider}
						surMotif={(texte) => (motif = texte)}
						rejetOuvert={confirmationRejet}
						surRejetOuvert={(ouvert) => (confirmationRejet = ouvert)}
						surRejeter={rejeter}
					/>
				{/key}
			{/if}
		</section>
	</div>
{/if}

<style>
	.file {
		display: grid;
		gap: var(--espace-4);
		grid-template-columns: 1fr;
	}

	@media (min-width: 64rem) {
		.file {
			grid-template-columns: minmax(16rem, 22rem) 1fr;
			align-items: start;
		}
	}

	.liste h2 {
		font-size: var(--taille-base);
		margin: var(--espace-3) 0 var(--espace-1);
	}

	.liste ul {
		list-style: none;
		margin: 0;
		padding: 0;
	}

	.element {
		display: flex;
		align-items: flex-start;
		gap: var(--espace-2);
	}

	.case-lot {
		flex: none;
		margin-top: var(--espace-3);
		min-width: var(--cible-min);
		min-height: var(--cible-min);
	}

	.ligne {
		display: flex;
		flex: 1;
		flex-direction: column;
		gap: var(--espace-1);
		min-height: var(--cible-min);
		padding: var(--espace-2);
		text-align: left;
		background: transparent;
		border: 1px solid var(--couleur-separateur);
		border-radius: var(--rayon);
		color: inherit;
		font: inherit;
		cursor: pointer;
	}

	.ligne[aria-current='true'] {
		border-color: var(--couleur-accent, currentColor);
		border-width: 2px;
	}

	.ligne-titre {
		font-weight: 600;
	}

	.texte-externe {
		unicode-bidi: isolate;
		overflow-wrap: anywhere;
	}

	.badges {
		display: flex;
		flex-wrap: wrap;
		gap: var(--espace-1);
	}

	.badge {
		display: inline-block;
		border: 1px solid currentColor;
		border-radius: var(--rayon);
		padding: 0 var(--espace-2);
		font-size: var(--taille-petite);
	}

	.niveau-faible {
		color: var(--couleur-erreur);
	}

	kbd {
		border: 1px solid var(--couleur-separateur);
		border-radius: var(--rayon);
		padding: 0 var(--espace-1);
		font-family: inherit;
	}
</style>
