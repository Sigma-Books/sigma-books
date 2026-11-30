<!--
	Fusion de deux tiers et rupture de fusion (administrateur : l'interface masque, le serveur
	décide, avec ré-authentification). La fusion est un lien en ajout seul : le tiers source est
	archivé, aucune écriture n'est réécrite (le tiers fait partie du contenu protégé des lignes
	validées), et les lettrages, l'échéancier et les éditions lisent le tiers cible. Elle se défait par
	une rupture, jamais par une suppression (ADR 0031 point 6).

	Choix repris de Tryton (`replace_ask_form.xml:5-8` : tiers à remplacer, tiers qui le remplace ;
	avertissement si les noms ou identifiants diffèrent, `party/party.py:1191-1216`, levé AVANT de
	remplacer, `:1218-1225`). Ces avertissements sont lus par l'aperçu en lecture seule de l'API
	(`GET …/fusion/apercu`, sans effet ni trace) et affichés avant la confirmation : « Continuer »
	appelle l'aperçu, la confirmation les montre. Les cibles proposées viennent de la recherche
	SERVEUR de la liste (code ou nom, tiers actifs) : simple aide au choix, le serveur contrôle seul
	la compatibilité. L'état « fusionné » vient de la fiche (`fusion`, `sources_fusion`) : seule une
	source de fusion non rompue se rompt, et un tiers engagé dans une fusion ne se fusionne pas
	(profondeur 1, ADR 0031 point 6). Le texte cherché (un nom) n'entre jamais dans l'adresse.
-->
<script lang="ts">
	import { onMount, tick } from 'svelte';
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import { resolve } from '$app/paths';
	import { ActionSensible } from '#lib/action-tiers.ts';
	import type { TypeIdentifiant } from '#lib/api/pays.ts';
	import {
		apercevoirFusionTiers,
		fusionnerTiers,
		listerPageTiers,
		RECHERCHE_TIERS_MAX,
		rompreFusionTiers,
		TAILLE_PAGE_TIERS,
		type ApercuFusion,
		type EnteteTiers,
		type FicheTiers,
		type ResultatFusion
	} from '#lib/api/tiers.ts';
	import { lireUuid, type Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import { ChargeurTiers } from '#lib/chargeur-tiers.ts';
	import { traduire } from '#lib/i18n/index.ts';
	import { executerSensible } from '#lib/reauthentification.svelte.ts';
	import {
		BORNES,
		candidatsFusion,
		diagnostiquerMotif,
		libelleTypeTiers,
		messageProbleme,
		messageTiers,
		rechercheAdmissible
	} from '#lib/tiers.ts';
	import AvertissementsTiers from './AvertissementsTiers.svelte';
	import MessagesAction from './MessagesAction.svelte';
	import '#lib/styles/editions.css';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		fiche: FicheTiers;
		/** Types d'identifiants légaux du pays (pack), pour nommer ceux qui diffèrent. */
		typesIdentifiants: readonly TypeIdentifiant[] | null;
		/** Relit la fiche après une action (ne doit pas faire échouer l'action). */
		onrelire: () => Promise<void>;
	}

	let { cabinet, dossier, fiche, typesIdentifiants, onrelire }: Props = $props();

	/** Pause de frappe avant d'interroger le serveur. */
	const DELAI_FRAPPE_MS = 300;

	// --- Fusion de ce tiers dans un autre ---
	let recherche = $state('');
	// Texte appliqué aux pages déjà lues : la page suivante suit la même recherche.
	let rechercheAppliquee = $state.raw('');
	let cibleId = $state('');
	// Cible choisie : gardée même si une nouvelle recherche ne la liste plus.
	let cibleChoisie = $state.raw<EnteteTiers | null>(null);
	let apercu = $state.raw<ApercuFusion | null>(null);
	let erreurApercu = $state.raw<ErreurApi | null>(null);
	let apercuEnCours = $state(false);
	let motif = $state('');
	let tente = $state(false);
	let zoneFusion = $state<HTMLElement>();
	let titreConfirmation = $state<HTMLElement>();

	const chargeur = new ChargeurTiers(
		{
			lirePage: (apres) =>
				listerPageTiers(api, cabinet, dossier, apres, TAILLE_PAGE_TIERS, {
					actif: true,
					...(rechercheAppliquee === '' ? {} : { q: rechercheAppliquee })
				})
		},
		() => (liste = chargeur.vue)
	);
	let liste = $state(chargeur.vue);
	let candidatsDemandes = $state(false);

	const fusion = new ActionSensible<ResultatFusion>(
		{
			executer: () => {
				const cible = lireUuid(cibleId);
				if (cible === null) throw new TypeError('cible');
				return fusionnerTiers(api, cabinet, dossier, fiche.id, cible, motif.trim());
			},
			executerSensible,
			actualiser: () => onrelire()
		},
		() => (vueFusion = fusion.vue)
	);
	let vueFusion = $state(fusion.vue);

	// --- Rupture de la fusion dont ce tiers est la source ---
	let motifRupture = $state('');
	let tenteRupture = $state(false);
	let zoneRupture = $state<HTMLElement>();
	const rupture = new ActionSensible<ResultatFusion>(
		{
			executer: () => rompreFusionTiers(api, cabinet, dossier, fiche.id, motifRupture.trim()),
			executerSensible,
			actualiser: () => onrelire()
		},
		() => (vueRupture = rupture.vue)
	);
	let vueRupture = $state(rupture.vue);

	onMount(() => () => {
		chargeur.detruire();
		fusion.detruire();
		rupture.detruire();
	});

	const candidats = $derived(candidatsFusion(liste.tiers, fiche));
	const options = $derived(
		cibleChoisie !== null && !candidats.some((t) => t.id === cibleChoisie?.id)
			? [cibleChoisie, ...candidats]
			: candidats
	);
	const cible = $derived(
		cibleChoisie !== null && cibleChoisie.id === cibleId ? cibleChoisie : null
	);
	const rechercheOk = $derived(rechercheAdmissible(recherche));

	// Chaque changement de la recherche (saisie valide) relit la liste depuis la première page.
	let premierPassage = true;
	$effect(() => {
		const saisie = recherche.trim();
		if (premierPassage) {
			premierPassage = false;
			return;
		}
		if (!candidatsDemandes || !rechercheAdmissible(saisie)) return;
		const minuteur = setTimeout(() => {
			rechercheAppliquee = saisie;
			chargeur.recommencer();
			void chargeur.charger();
		}, DELAI_FRAPPE_MS);
		return () => clearTimeout(minuteur);
	});

	function choisirCible(): void {
		cibleChoisie = options.find((t) => t.id === cibleId) ?? null;
	}
	const problemeMotif = $derived(tente ? diagnostiquerMotif(motif) : null);
	const problemeRupture = $derived(tenteRupture ? diagnostiquerMotif(motifRupture) : null);

	/** Amène le focus sur un élément (après un changement d'écran, le bouton cliqué a disparu). */
	async function focaliser(id: string): Promise<void> {
		await tick();
		document.getElementById(id)?.focus();
	}

	async function chercherCibles(): Promise<void> {
		candidatsDemandes = true;
		await focaliser('fusion-recherche');
		await chargeur.charger();
	}

	async function continuerFusion(evenement: SubmitEvent): Promise<void> {
		evenement.preventDefault();
		tente = true;
		if (cible === null || diagnostiquerMotif(motif) !== null || apercuEnCours) return;
		// Les avertissements (noms ou identifiants différents) sont lus AVANT la confirmation, sans
		// effet ni trace ; sans eux, la confirmation n'est pas proposée (même refus que la fusion).
		apercuEnCours = true;
		erreurApercu = null;
		apercu = null;
		try {
			apercu = await apercevoirFusionTiers(api, cabinet, dossier, fiche.id, cible.id);
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreurApercu = e;
			return;
		} finally {
			apercuEnCours = false;
		}
		fusion.preparer();
		await tick();
		titreConfirmation?.focus();
	}

	async function lancerFusion(): Promise<void> {
		await fusion.confirmer();
		await tick();
		zoneFusion?.focus();
	}

	async function continuerRupture(evenement: SubmitEvent): Promise<void> {
		evenement.preventDefault();
		tenteRupture = true;
		if (diagnostiquerMotif(motifRupture) !== null) return;
		rupture.preparer();
		await focaliser('rupture-confirmation');
	}

	async function modifierFusion(): Promise<void> {
		apercu = null;
		fusion.retour();
		await focaliser('fusion-motif');
	}

	async function modifierRupture(): Promise<void> {
		rupture.retour();
		await focaliser('rupture-motif');
	}

	async function autreFusion(): Promise<void> {
		apercu = null;
		cibleChoisie = null;
		cibleId = '';
		fusion.recommencer();
		await focaliser('titre-fusion');
	}

	async function fermerRupture(): Promise<void> {
		rupture.recommencer();
		await focaliser('titre-rupture');
	}

	async function lancerRupture(): Promise<void> {
		await rupture.confirmer();
		await tick();
		zoneRupture?.focus();
	}
</script>

<section aria-labelledby="titre-fusion">
	<h2 id="titre-fusion" tabindex="-1">Fusion avec un autre tiers</h2>
	<p class="aide">{traduire('tiers.fusion.explication')}</p>

	<MessagesAction
		vue={vueFusion}
		contexte="fusion"
		echec="La fusion n’a pas été faite."
		reauthAnnulee={traduire('tiers.fusion.reauth_annulee')}
		incertaine={traduire('tiers.fusion.incertaine')}
		bind:zone={zoneFusion}
	/>

	{#if vueFusion.phase === 'fait'}
		{#if vueFusion.resultat}
			{@const r = vueFusion.resultat}
			<div class="message message-succes" role="status">
				<p>
					Fusion enregistrée : ce tiers est
					{r.source_archivee ? 'archivé et ' : ''}lu désormais comme le tiers cible dans les
					lettrages, l’échéancier et les éditions. Aucune écriture n’a été modifiée.
				</p>
				<p>
					<a href={resolve(`tiers/fiche/?cabinet=${cabinet}&dossier=${dossier}&tiers=${r.cible}`)}>
						Ouvrir la fiche du tiers cible
					</a>
				</p>
			</div>
			<AvertissementsTiers
				avertissements={r.avertissements}
				typesIdentifiants={null}
				{cabinet}
				{dossier}
			/>
		{/if}
		<button type="button" class="bouton bouton-secondaire" onclick={autreFusion}>
			Faire une autre fusion
		</button>
	{:else if fiche.fusion !== null}
		<!-- État lu de la fiche (Tryton `replaced_by`, `party/party.py:76-78`) : aucune nouvelle fusion. -->
		<div class="message message-avertissement" role="status">
			<p>
				Ce tiers est <strong>fusionné</strong> dans un autre tiers (voir le haut de la fiche) : il ne
				peut pas être fusionné à nouveau. La fusion se défait par une rupture, ci-dessous.
			</p>
		</div>
	{:else if fiche.sources_fusion.length > 0}
		<div class="message message-avertissement" role="status">
			<p>
				{fiche.sources_fusion.length}
				{fiche.sources_fusion.length > 1 ? 'tiers sont fusionnés' : 'tiers est fusionné'} dans ce tiers
				: il ne peut donc pas être fusionné lui-même (une fusion n’est jamais chaînée).
			</p>
			<ul>
				{#each fiche.sources_fusion as source, n (source)}
					<li>
						<a href={resolve(`tiers/fiche/?cabinet=${cabinet}&dossier=${dossier}&tiers=${source}`)}>
							Ouvrir la fiche du tiers fusionné ({n + 1})
						</a>
					</li>
				{/each}
			</ul>
		</div>
	{:else if vueFusion.phase === 'confirmation' && cible !== null}
		<div class="message message-avertissement" role="alert">
			<p id="titre-confirmation-fusion" tabindex="-1" bind:this={titreConfirmation}>
				<strong>Confirmer la fusion.</strong>
			</p>
			<ul>
				<li>
					Tiers source (archivé, puis lu comme la cible) : <bdi>{fiche.nom}</bdi>
					(<span class="mono">{fiche.code}</span>).
				</li>
				<li>
					Tiers cible : <bdi>{cible.nom}</bdi> (<span class="mono">{cible.code}</span>), {libelleTypeTiers(
						cible.type
					)}, compte <span class="mono">{cible.compte_collectif}</span>.
				</li>
				<li>Motif : <bdi>{motif.trim()}</bdi></li>
			</ul>
			{#if apercu !== null && apercu.cible === cible.id}
				{#if apercu.avertissements.length === 0}
					<p>Aucune différence de nom ni d’identifiant légal entre les deux tiers.</p>
				{:else}
					<AvertissementsTiers
						avertissements={apercu.avertissements}
						{typesIdentifiants}
						{cabinet}
						{dossier}
					/>
				{/if}
			{/if}
			<p>
				Les écritures déjà validées ne sont pas réécrites. La fusion se défait par une rupture
				(refusée si un lettrage depuis la fusion associe des lignes des deux tiers), jamais par une
				suppression. Le serveur contrôle les conditions et vous demande de vous ré-authentifier si
				besoin.
			</p>
		</div>
		<div class="barre-actions">
			<button type="button" class="bouton" disabled={vueFusion.enCours} onclick={lancerFusion}>
				Fusionner définitivement dans ce tiers cible
			</button>
			<button
				type="button"
				class="bouton bouton-secondaire"
				disabled={vueFusion.enCours}
				onclick={modifierFusion}
			>
				Modifier
			</button>
		</div>
	{:else}
		<form onsubmit={continuerFusion} novalidate>
			<p>Fusionner <bdi>{fiche.nom}</bdi> (<span class="mono">{fiche.code}</span>) dans :</p>
			{#if !candidatsDemandes}
				<button type="button" class="bouton bouton-secondaire" onclick={chercherCibles}>
					Choisir le tiers cible
				</button>
			{:else}
				<div class="champ">
					<label for="fusion-recherche">Chercher le tiers cible (code ou nom)</label>
					<input
						id="fusion-recherche"
						type="search"
						autocomplete="off"
						maxlength={RECHERCHE_TIERS_MAX}
						aria-invalid={!rechercheOk}
						aria-describedby="fusion-recherche-aide"
						bind:value={recherche}
					/>
					<span id="fusion-recherche-aide" class="aide">
						Sont proposés les tiers actifs, quels que soient leur type et leur compte collectif ; la
						recherche porte sur tous les tiers du dossier ({liste.tiers.length} chargé(s)). Le serveur
						contrôle la fusion.
					</span>
					{#if !rechercheOk}
						<span class="erreur-champ" role="alert">
							La recherche ne peut contenir ni caractère de contrôle ni plus de {RECHERCHE_TIERS_MAX}
							caractères.
						</span>
					{/if}
				</div>
				{#if liste.erreur}
					<div class="message message-erreur" role="alert">
						<p>Les tiers n’ont pas pu être chargés. Réessayez.</p>
					</div>
				{/if}
				<div class="champ">
					<label for="fusion-cible">Tiers cible</label>
					<select
						id="fusion-cible"
						required
						aria-describedby={tente && cible === null ? 'fusion-cible-erreur' : undefined}
						aria-invalid={tente && cible === null}
						bind:value={cibleId}
						onchange={choisirCible}
					>
						<option value="">Choisir…</option>
						{#each options as t (t.id)}
							<option value={t.id}>{t.code} — {t.nom}</option>
						{/each}
					</select>
					{#if tente && cible === null}
						<span id="fusion-cible-erreur" class="erreur-champ" role="alert">
							Choisissez le tiers cible.
						</span>
					{/if}
				</div>
				{#if liste.suite !== null}
					<button
						type="button"
						class="bouton bouton-secondaire"
						disabled={liste.enCours}
						onclick={() => chargeur.charger()}
					>
						{liste.enCours ? 'Chargement…' : 'Charger les tiers suivants'}
					</button>
				{:else if liste.enCours}
					<p class="aide" role="status">Chargement des tiers…</p>
				{:else if candidats.length === 0}
					<p class="aide">Aucun autre tiers actif ne correspond.</p>
				{/if}
				<div class="champ">
					<label for="fusion-motif">Motif de la fusion</label>
					<input
						id="fusion-motif"
						type="text"
						autocomplete="off"
						required
						maxlength={BORNES.motif}
						aria-describedby={problemeMotif ? 'fusion-motif-erreur' : undefined}
						aria-invalid={problemeMotif !== null}
						bind:value={motif}
					/>
					{#if problemeMotif}
						<span id="fusion-motif-erreur" class="erreur-champ" role="alert">
							{messageProbleme(problemeMotif)}
						</span>
					{/if}
				</div>
				{#if erreurApercu}
					<div class="message message-erreur" role="alert">
						<p>
							Les différences entre les deux tiers n’ont pas pu être vérifiées.
							{messageTiers(erreurApercu, 'fusion')}
						</p>
					</div>
				{/if}
				<button type="submit" class="bouton" disabled={apercuEnCours}>
					{apercuEnCours ? 'Vérification…' : 'Continuer'}
				</button>
			{/if}
		</form>
	{/if}
</section>

<!-- Seule la source d'une fusion non rompue se rompt (lu de la fiche) ; la rupture faite reste affichée. -->
{#if fiche.fusion !== null || vueRupture.phase === 'fait'}
	<section aria-labelledby="titre-rupture">
		<h2 id="titre-rupture" tabindex="-1">Rompre la fusion de ce tiers</h2>
		<p class="aide">{traduire('tiers.fusion.rupture_explication')}</p>

		<MessagesAction
			vue={vueRupture}
			contexte="rupture"
			echec="La rupture n’a pas été faite."
			reauthAnnulee={traduire('tiers.fusion.reauth_annulee')}
			incertaine={traduire('tiers.fusion.incertaine')}
			bind:zone={zoneRupture}
		/>

		{#if vueRupture.phase === 'fait'}
			{#if vueRupture.resultat}
				<div class="message message-succes" role="status">
					<p>{traduire('tiers.fusion.rupture_faite')}</p>
				</div>
			{/if}
			<button type="button" class="bouton bouton-secondaire" onclick={fermerRupture}>
				Fermer
			</button>
		{:else if vueRupture.phase === 'confirmation'}
			<div class="message message-avertissement" role="alert">
				<p id="rupture-confirmation" tabindex="-1">
					<strong>Confirmer la rupture de la fusion de ce tiers.</strong>
				</p>
				<p>{traduire('tiers.fusion.rupture_effets')}</p>
				<p>Motif : <bdi>{motifRupture.trim()}</bdi></p>
			</div>
			<div class="barre-actions">
				<button type="button" class="bouton" disabled={vueRupture.enCours} onclick={lancerRupture}>
					Rompre la fusion
				</button>
				<button
					type="button"
					class="bouton bouton-secondaire"
					disabled={vueRupture.enCours}
					onclick={modifierRupture}
				>
					Modifier
				</button>
			</div>
		{:else}
			<form onsubmit={continuerRupture} novalidate>
				<div class="champ">
					<label for="rupture-motif">Motif de la rupture</label>
					<input
						id="rupture-motif"
						type="text"
						autocomplete="off"
						required
						maxlength={BORNES.motif}
						aria-describedby={problemeRupture ? 'rupture-motif-erreur' : undefined}
						aria-invalid={problemeRupture !== null}
						bind:value={motifRupture}
					/>
					{#if problemeRupture}
						<span id="rupture-motif-erreur" class="erreur-champ" role="alert">
							{messageProbleme(problemeRupture)}
						</span>
					{/if}
				</div>
				<button type="submit" class="bouton bouton-secondaire">Continuer</button>
			</form>
		{/if}
	</section>
{/if}

<style>
	.erreur-champ {
		color: var(--couleur-erreur);
		font-size: var(--taille-petite);
	}
</style>
